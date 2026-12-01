use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
};

use super::{BlockId, Chunk, ChunkCoord, WorldConfig};

const FILE_MAGIC: &[u8; 8] = b"TCHNK001";
const MAX_CHUNK_BYTES: usize = 64 * 64 * 64;

/// Armazenamento por arquivo, um arquivo versionado para cada coordenada de chunk.
/// A pasta é separada por tamanho, altura máxima, tipo de terreno e seed.
#[derive(Clone, Debug)]
pub struct ChunkStore {
    directory: PathBuf,
    pending_saves: Arc<(Mutex<std::collections::HashMap<ChunkCoord, usize>>, Condvar)>,
}

impl ChunkStore {
    pub fn new(
        root: impl AsRef<Path>,
        config: WorldConfig,
        terrain_mode: super::TerrainMode,
        terrain_seed: u32,
    ) -> Self {
        let directory = root.as_ref().join(format!(
            "size{}_height{}_{}_seed{}",
            config.chunk_size,
            config.layer_height,
            terrain_mode.as_str(),
            terrain_seed
        ));
        Self {
            directory,
            pending_saves: Arc::new((Mutex::new(std::collections::HashMap::new()), Condvar::new())),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn load_chunk(
        &self,
        config: WorldConfig,
        coord: ChunkCoord,
    ) -> Result<Option<Chunk>, String> {
        self.wait_for_pending_saves(coord);
        let path = self.chunk_path(coord);
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(format!(
                    "Não foi possível abrir {}: {error}",
                    path.display()
                ));
            }
        };

        let mut magic = [0_u8; 8];
        file.read_exact(&mut magic)
            .map_err(|error| format!("Cabeçalho incompleto em {}: {error}", path.display()))?;
        if &magic != FILE_MAGIC {
            return Err(format!("Versão ou assinatura inválida em {}.", path.display()));
        }

        let size = read_i32(&mut file, &path)?;
        let stored_coord = ChunkCoord::new(
            read_i32(&mut file, &path)?,
            read_i32(&mut file, &path)?,
            read_i32(&mut file, &path)?,
        );
        let payload_len = read_u32(&mut file, &path)? as usize;
        let checksum = read_u32(&mut file, &path)?;

        if size != config.chunk_size || stored_coord != coord {
            return Err(format!(
                "Metadados incompatíveis no arquivo {}.",
                path.display()
            ));
        }

        let size_usize = size as usize;
        let expected_len = size_usize
            .checked_mul(size_usize)
            .and_then(|volume| volume.checked_mul(size_usize))
            .ok_or_else(|| "Volume de chunk excede o limite numérico.".to_owned())?;

        if payload_len != expected_len || payload_len > MAX_CHUNK_BYTES {
            return Err(format!(
                "Tamanho de dados inválido em {}: {payload_len} bytes.",
                path.display()
            ));
        }

        let mut payload = vec![0_u8; payload_len];
        file.read_exact(&mut payload)
            .map_err(|error| format!("Dados incompletos em {}: {error}", path.display()))?;

        let mut trailing = [0_u8; 1];
        if file
            .read(&mut trailing)
            .map_err(|error| format!("Falha ao verificar {}: {error}", path.display()))?
            != 0
        {
            return Err(format!("Dados excedentes em {}.", path.display()));
        }

        if checksum_bytes(&payload) != checksum {
            return Err(format!("Checksum inválido em {}.", path.display()));
        }

        Chunk::from_block_bytes(coord, size, &payload).map(Some)
    }

    pub fn save_chunk(&self, chunk: &Chunk) -> Result<(), String> {
        let coord = chunk.coord();
        self.begin_pending_save(coord);
        let result = self.save_chunk_unlocked(chunk);
        self.finish_pending_save(coord);
        result
    }

    fn save_chunk_unlocked(&self, chunk: &Chunk) -> Result<(), String> {
        fs::create_dir_all(&self.directory).map_err(|error| {
            format!(
                "Não foi possível criar {}: {error}",
                self.directory.display()
            )
        })?;

        let destination = self.chunk_path(chunk.coord());
        let temporary = destination.with_extension("tmp");
        let payload = chunk.block_bytes();
        if payload.len() > MAX_CHUNK_BYTES {
            return Err("Chunk excede o tamanho máximo permitido para persistência.".to_owned());
        }

        {
            let mut file = File::create(&temporary).map_err(|error| {
                format!("Não foi possível criar {}: {error}", temporary.display())
            })?;
            file.write_all(FILE_MAGIC)
                .and_then(|_| file.write_all(&chunk.size().to_le_bytes()))
                .and_then(|_| file.write_all(&chunk.coord().x.to_le_bytes()))
                .and_then(|_| file.write_all(&chunk.coord().y.to_le_bytes()))
                .and_then(|_| file.write_all(&chunk.coord().z.to_le_bytes()))
                .and_then(|_| file.write_all(&(payload.len() as u32).to_le_bytes()))
                .and_then(|_| file.write_all(&checksum_bytes(&payload).to_le_bytes()))
                .and_then(|_| file.write_all(&payload))
                .and_then(|_| file.sync_all())
                .map_err(|error| {
                    format!("Falha ao gravar {}: {error}", temporary.display())
                })?;
        }

        // Windows não substitui um destino existente com fs::rename.
        if destination.exists() {
            fs::remove_file(&destination).map_err(|error| {
                format!("Não foi possível substituir {}: {error}", destination.display())
            })?;
        }
        fs::rename(&temporary, &destination).map_err(|error| {
            format!(
                "Não foi possível finalizar {}: {error}",
                destination.display()
            )
        })?;
        Ok(())
    }

    /// Marca uma escrita antes de enfileirá-la para que uma leitura do mesmo
    /// chunk aguarde a conclusão da gravação pendente.
    pub(crate) fn begin_pending_save(&self, coord: ChunkCoord) {
        let (pending, _) = &*self.pending_saves;
        if let Ok(mut pending) = pending.lock() {
            *pending.entry(coord).or_insert(0) += 1;
        }
    }

    pub(crate) fn finish_pending_save(&self, coord: ChunkCoord) {
        let (pending, ready) = &*self.pending_saves;
        if let Ok(mut pending) = pending.lock() {
            if let Some(count) = pending.get_mut(&coord) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    pending.remove(&coord);
                }
            }
            ready.notify_all();
        }
    }

    fn wait_for_pending_saves(&self, coord: ChunkCoord) {
        let (pending, ready) = &*self.pending_saves;
        let Ok(mut pending) = pending.lock() else {
            return;
        };

        while pending.get(&coord).copied().unwrap_or(0) > 0 {
            pending = match ready.wait(pending) {
                Ok(pending) => pending,
                Err(_) => return,
            };
        }
    }

    fn chunk_path(&self, coord: ChunkCoord) -> PathBuf {
        self.directory
            .join(format!("chunk_{}_{}_{}.bin", coord.x, coord.y, coord.z))
    }
}

fn read_i32(file: &mut File, path: &Path) -> Result<i32, String> {
    let mut bytes = [0_u8; 4];
    file.read_exact(&mut bytes)
        .map_err(|error| format!("Cabeçalho incompleto em {}: {error}", path.display()))?;
    Ok(i32::from_le_bytes(bytes))
}

fn read_u32(file: &mut File, path: &Path) -> Result<u32, String> {
    let mut bytes = [0_u8; 4];
    file.read_exact(&mut bytes)
        .map_err(|error| format!("Cabeçalho incompleto em {}: {error}", path.display()))?;
    Ok(u32::from_le_bytes(bytes))
}

fn checksum_bytes(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811C_9DC5, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn test_directory() -> PathBuf {
        let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "teste_craicao_chunk_store_{}_{}",
            std::process::id(),
            id
        ))
    }

    #[test]
    fn saved_chunk_roundtrips_all_block_ids_and_coordinates() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 8,
            chunk_radius: 0,
        };
        let store = ChunkStore::new(
            test_directory(),
            config,
            super::super::TerrainMode::Flat,
            0,
        );
        let coord = ChunkCoord::new(-2, 0, 5);
        let mut chunk = Chunk::new_with_size(coord, config.chunk_size);
        chunk.set_local(1, 2, 3, BlockId::Ground);

        store.save_chunk(&chunk).unwrap();
        let loaded = store.load_chunk(config, coord).unwrap().unwrap();

        assert_eq!(loaded.coord(), coord);
        assert_eq!(loaded.get_local(1, 2, 3), BlockId::Ground);
        assert_eq!(loaded.get_local(0, 0, 0), BlockId::Air);

        fs::remove_dir_all(store.directory().parent().unwrap()).unwrap();
    }

    #[test]
    fn missing_chunk_returns_none() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 8,
            chunk_radius: 0,
        };
        let store = ChunkStore::new(
            test_directory(),
            config,
            super::super::TerrainMode::Flat,
            0,
        );

        assert!(store.load_chunk(config, ChunkCoord::new(0, 0, 0)).unwrap().is_none());
    }
}
