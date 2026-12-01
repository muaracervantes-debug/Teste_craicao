use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, mpsc},
    thread::{self, JoinHandle},
};

use super::{Chunk, ChunkCoord, TerrainMode, WorldConfig, generate_chunk};

const MAX_QUEUED_JOBS: usize = 2048;

struct ChunkJob {
    config: WorldConfig,
    coord: ChunkCoord,
    terrain_mode: TerrainMode,
    terrain_seed: u32,
    generation: u64,
}

struct QueueState {
    jobs: VecDeque<ChunkJob>,
    stopping: bool,
}

struct SharedQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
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
        });
        let (result_sender, result_receiver) = mpsc::channel();
        let mut workers = Vec::with_capacity(worker_count);

        for _ in 0..worker_count {
            let shared_queue = Arc::clone(&shared);
            let result_sender = result_sender.clone();
            workers.push(thread::spawn(move || {
                loop {
                    let job = {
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

                        if state.stopping {
                            return;
                        }

                        state.jobs.pop_front()
                    };

                    let Some(job) = job else {
                        continue;
                    };

                    let chunk =
                        generate_chunk(job.config, job.coord, job.terrain_mode, job.terrain_seed);
                    if result_sender
                        .send(GeneratedChunk {
                            chunk,
                            generation: job.generation,
                        })
                        .is_err()
                    {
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

    pub fn request(
        &self,
        config: WorldConfig,
        coord: ChunkCoord,
        terrain_mode: TerrainMode,
        terrain_seed: u32,
        generation: u64,
    ) -> bool {
        let Ok(mut state) = self.shared.state.lock() else {
            return false;
        };

        if state.stopping || state.jobs.len() >= MAX_QUEUED_JOBS {
            return false;
        }

        state.jobs.push_back(ChunkJob {
            config,
            coord,
            terrain_mode,
            terrain_seed,
            generation,
        });
        self.shared.ready.notify_one();
        true
    }

    /// Descarta solicitações ainda não iniciadas, por exemplo ao mudar a região ativa.
    /// Tarefas já em execução terminam normalmente e são filtradas pelo epoch do resultado.
    pub fn cancel_pending(&self) -> usize {
        let Ok(mut state) = self.shared.state.lock() else {
            return 0;
        };
        let discarded = state.jobs.len();
        state.jobs.clear();
        discarded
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

        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_generate_requested_chunks_without_changing_coordinates() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 8,
            chunk_radius: 0,
        };
        let coord = ChunkCoord::new(-3, 0, 5);
        let pool = ChunkWorkerPool::new(1);
        assert!(pool.request(config, coord, TerrainMode::Flat, 0, 17));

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
}
