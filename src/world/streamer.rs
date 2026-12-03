use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use super::{Chunk, ChunkCoord, ChunkStore, TerrainMode, WorldConfig, generate_chunk};

const MAX_QUEUED_GENERATION_JOBS: usize = 2048;
const MAX_QUEUED_SAVE_JOBS: usize = 256;

struct ChunkJob {
    config: WorldConfig,
    coord: ChunkCoord,
    terrain_mode: TerrainMode,
    terrain_seed: u32,
    generation: u64,
    store: ChunkStore,
}

enum WorkerTask {
    Generate(ChunkJob),
    Save { store: ChunkStore, chunk: Chunk },
}

struct QueueState {
    jobs: VecDeque<WorkerTask>,
    stopping: bool,
}

struct SharedQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
    active_generation_jobs: AtomicUsize,
}

pub struct GeneratedChunk {
    pub chunk: Chunk,
    pub generation: u64,
}

pub struct ChunkWorkerPool {
    shared: Arc<SharedQueue>,
    result_receiver: mpsc::Receiver<GeneratedChunk>,
    workers: Vec<JoinHandle<()>>,
}

impl ChunkWorkerPool {
    pub fn new(worker_count: usize) -> Self {
        let worker_count = worker_count.clamp(1, 8);
        let shared = Arc::new(SharedQueue {
            state: Mutex::new(QueueState {
                jobs: VecDeque::new(),
                stopping: false,
            }),
            ready: Condvar::new(),
            active_generation_jobs: AtomicUsize::new(0),
        });
        let (result_sender, result_receiver) = mpsc::channel();
        let mut workers = Vec::with_capacity(worker_count);

        for _ in 0..worker_count {
            let shared_queue = Arc::clone(&shared);
            let result_sender = result_sender.clone();
            workers.push(thread::spawn(move || {
                loop {
                    let task = {
                        let mut state = match shared_queue.state.lock() {
                            Ok(state) => state,
                            Err(_) => return,
                        };

                        while state.jobs.is_empty() && !state.stopping {
                            state = match shared_queue.ready.wait(state) {
                                Ok(state) => state,
                                Err(_) => return,
                            };
                        }

                        if state.stopping && state.jobs.is_empty() {
                            return;
                        }

                        let task = state.jobs.pop_front();
                        if matches!(task.as_ref(), Some(WorkerTask::Generate(_))) {
                            // Incrementa ainda sob o lock da fila para que uma leitura
                            // de workload nunca observe fila vazia e zero tarefas ativas
                            // entre a retirada do job e o início do processamento.
                            shared_queue
                                .active_generation_jobs
                                .fetch_add(1, Ordering::AcqRel);
                        }
                        task
                    };

                    let Some(task) = task else {
                        continue;
                    };
                    let is_generation = matches!(&task, WorkerTask::Generate(_));

                    let should_stop = match task {
                        WorkerTask::Generate(job) => {
                            let chunk = match job.store.load_chunk(job.config, job.coord) {
                                Ok(Some(chunk)) => chunk,
                                Ok(None) => generate_chunk(
                                    job.config,
                                    job.coord,
                                    job.terrain_mode,
                                    job.terrain_seed,
                                ),
                                Err(error) => {
                                    eprintln!(
                                        "Cache de chunk rejeitado em {:?}: {error}. Regenerando.",
                                        job.coord
                                    );
                                    generate_chunk(
                                        job.config,
                                        job.coord,
                                        job.terrain_mode,
                                        job.terrain_seed,
                                    )
                                }
                            };

                            result_sender
                                .send(GeneratedChunk {
                                    chunk,
                                    generation: job.generation,
                                })
                                .is_err()
                        }
                        WorkerTask::Save { store, chunk } => {
                            let coord = chunk.coord();
                            if let Err(error) = store.save_chunk(&chunk) {
                                eprintln!("Falha ao persistir chunk {coord:?}: {error}");
                            }
                            store.finish_pending_save(coord);
                            false
                        }
                    };

                    if is_generation {
                        shared_queue
                            .active_generation_jobs
                            .fetch_sub(1, Ordering::AcqRel);
                    }
                    if should_stop {
                        return;
                    }
                }
            }));
        }

        Self {
            shared,
            result_receiver,
            workers,
        }
    }

    pub fn new_default() -> Self {
        let available = thread::available_parallelism()
            .map_or(2, |count| count.get())
            .saturating_sub(1)
            .clamp(1, 4);
        Self::new(available)
    }

    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }

    /// Limite de jobs de geração que podem aguardar na fila.
    pub fn generation_queue_capacity(&self) -> usize {
        MAX_QUEUED_GENERATION_JOBS
    }

    /// Retorna a quantidade de gerações ainda enfileiradas e em execução.
    /// Usado pelo benchmark de streaming para medir a pressão real sobre o pool.
    pub fn generation_workload(&self) -> (usize, usize) {
        let queued = self
            .shared
            .state
            .lock()
            .map(|state| {
                state
                    .jobs
                    .iter()
                    .filter(|task| matches!(task, WorkerTask::Generate(_)))
                    .count()
            })
            .unwrap_or(0);
        let active = self
            .shared
            .active_generation_jobs
            .load(Ordering::Acquire);
        (queued, active)
    }

    pub fn request(
        &self,
        config: WorldConfig,
        coord: ChunkCoord,
        terrain_mode: TerrainMode,
        terrain_seed: u32,
        generation: u64,
        store: ChunkStore,
    ) -> bool {
        let Ok(mut state) = self.shared.state.lock() else {
            return false;
        };

        let queued_generation_jobs = state
            .jobs
            .iter()
            .filter(|task| matches!(task, WorkerTask::Generate(_)))
            .count();

        if state.stopping || queued_generation_jobs >= MAX_QUEUED_GENERATION_JOBS {
            return false;
        }

        state.jobs.push_back(WorkerTask::Generate(ChunkJob {
            config,
            coord,
            terrain_mode,
            terrain_seed,
            generation,
            store,
        }));
        self.shared.ready.notify_one();
        true
    }

    /// Transfere a propriedade do chunk para a fila de persistência.
    /// Se a fila de escrita estiver cheia, devolve o chunk para salvamento síncrono.
    pub fn request_save(&self, store: ChunkStore, chunk: Chunk) -> Result<(), Chunk> {
        let Ok(mut state) = self.shared.state.lock() else {
            return Err(chunk);
        };

        let queued_save_jobs = state
            .jobs
            .iter()
            .filter(|task| matches!(task, WorkerTask::Save { .. }))
            .count();

        if state.stopping || queued_save_jobs >= MAX_QUEUED_SAVE_JOBS {
            return Err(chunk);
        }

        store.begin_pending_save(chunk.coord());
        state.jobs.push_back(WorkerTask::Save { store, chunk });
        self.shared.ready.notify_one();
        Ok(())
    }

    /// Descarta geração ainda não iniciada; tarefas de escrita permanecem na fila.
    pub fn cancel_pending(&self) -> usize {
        let Ok(mut state) = self.shared.state.lock() else {
            return 0;
        };

        let before = state.jobs.len();
        state
            .jobs
            .retain(|task| matches!(task, WorkerTask::Save { .. }));
        before - state.jobs.len()
    }

    pub fn try_recv(&self) -> Option<GeneratedChunk> {
        self.result_receiver.try_recv().ok()
    }
}

impl Drop for ChunkWorkerPool {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.stopping = true;
            self.shared.ready.notify_all();
        }

        // Os workers drenam as tarefas de salvamento que restarem antes de terminar.
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store(config: WorldConfig) -> ChunkStore {
        let root =
            std::env::temp_dir().join(format!("teste_craicao_worker_store_{}", std::process::id()));
        ChunkStore::new(root, config, TerrainMode::Flat, 0)
    }

    #[test]
    fn workers_generate_requested_chunks_without_changing_coordinates() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 8,
            chunk_radius: 0,
        };
        let coord = ChunkCoord::new(-3, 0, 5);
        let pool = ChunkWorkerPool::new(1);
        assert!(pool.request(config, coord, TerrainMode::Flat, 0, 17, test_store(config),));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if let Some(result) = pool.try_recv() {
                assert_eq!(result.generation, 17);
                assert_eq!(result.chunk.coord(), coord);
                break;
            }

            assert!(
                std::time::Instant::now() < deadline,
                "Worker não retornou o chunk dentro do prazo."
            );
            thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn cancelling_generation_does_not_cancel_save_jobs() {
        let config = WorldConfig {
            chunk_size: 4,
            layer_height: 1,
            chunk_radius: 0,
        };
        let pool = ChunkWorkerPool::new(1);
        let store = test_store(config);
        let mut chunk = Chunk::new_with_size(ChunkCoord::new(0, 0, 0), config.chunk_size);
        chunk.set_local(1, 0, 1, super::super::BlockId::Ground);

        assert!(pool.request(
            config,
            ChunkCoord::new(0, 0, 0),
            TerrainMode::Flat,
            0,
            1,
            store.clone(),
        ));
        assert!(pool.request_save(store, chunk).is_ok());
        pool.cancel_pending();
    }
}
