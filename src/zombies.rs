use crate::{
    mesh::Vertex,
    world::{BlockId, BlockPos, World, WorldConfig},
};
use glam::{Vec2, Vec3};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    f32::consts::TAU,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

const GRID_SPACING: f32 = 4.0;
const FLOW_REFRESH: Duration = Duration::from_millis(250);
const ZOMBIE_SPEED: f32 = 3.0;
const ZOMBIE_RADIUS: f32 = 0.42;
const DISC_SEGMENTS: usize = 12;
pub const MAX_ZOMBIES: usize = 10_000;
static NEXT_SPAWN_SEED: AtomicU32 = AtomicU32::new(0xA341_316C);
const PLAYER_RADIUS: f32 = 0.62;

#[derive(Clone, Copy, Debug)]
struct Zombie {
    position: Vec3,
    speed: f32,
}

struct FlowField {
    min_x: f32,
    min_z: f32,
    width: usize,
    height: usize,
    surface_heights: Vec<f32>,
    directions: Vec<Vec2>,
}

impl FlowField {
    fn build(world: &World, config: WorldConfig, target: Vec3) -> Self {
        let world_side = ((config.chunk_radius * 2 + 1) * config.chunk_size) as f32;
        let center_chunk_x = (target.x.floor() as i32).div_euclid(config.chunk_size);
        let center_chunk_z = (target.z.floor() as i32).div_euclid(config.chunk_size);
        let min_x = ((center_chunk_x - config.chunk_radius) * config.chunk_size) as f32;
        let min_z = ((center_chunk_z - config.chunk_radius) * config.chunk_size) as f32;
        let width = (world_side / GRID_SPACING).ceil() as usize + 1;
        let height = width;
        let cell_count = width * height;

        let mut surface_heights = vec![0.0; cell_count];
        for z in 0..height {
            for x in 0..width {
                let world_x = (min_x + x as f32 * GRID_SPACING).floor() as i32;
                let world_z = (min_z + z as f32 * GRID_SPACING).floor() as i32;
                surface_heights[z * width + x] = surface_height(world, world_x, world_z);
            }
        }

        let target_x = ((target.x - min_x) / GRID_SPACING)
            .round()
            .clamp(0.0, (width - 1) as f32) as usize;
        let target_z = ((target.z - min_z) / GRID_SPACING)
            .round()
            .clamp(0.0, (height - 1) as f32) as usize;
        let target_index = target_z * width + target_x;

        let mut distances = vec![u32::MAX; cell_count];
        let mut queue = BinaryHeap::new();
        distances[target_index] = 0;
        queue.push(Reverse((0_u32, target_index)));

        const NEIGHBORS: [(isize, isize, u32); 8] = [
            (-1, -1, 1414),
            (0, -1, 1000),
            (1, -1, 1414),
            (-1, 0, 1000),
            (1, 0, 1000),
            (-1, 1, 1414),
            (0, 1, 1000),
            (1, 1, 1414),
        ];

        while let Some(Reverse((distance, index))) = queue.pop() {
            if distance != distances[index] {
                continue;
            }
            let x = (index % width) as isize;
            let z = (index / width) as isize;
            for (dx, dz, base_cost) in NEIGHBORS {
                let nx = x + dx;
                let nz = z + dz;
                if nx < 0 || nz < 0 || nx >= width as isize || nz >= height as isize {
                    continue;
                }
                let next = nz as usize * width + nx as usize;
                let slope = (surface_heights[next] - surface_heights[index]).abs();
                let slope_cost = (slope * 450.0).round() as u32;
                let candidate = distance.saturating_add(base_cost + slope_cost);
                if candidate < distances[next] {
                    distances[next] = candidate;
                    queue.push(Reverse((candidate, next)));
                }
            }
        }

        let mut directions = vec![Vec2::ZERO; cell_count];
        for index in 0..cell_count {
            if index == target_index || distances[index] == u32::MAX {
                continue;
            }
            let x = (index % width) as isize;
            let z = (index / width) as isize;
            let mut best_distance = distances[index];
            let mut best_direction = Vec2::ZERO;
            for (dx, dz, _) in NEIGHBORS {
                let nx = x + dx;
                let nz = z + dz;
                if nx < 0 || nz < 0 || nx >= width as isize || nz >= height as isize {
                    continue;
                }
                let next = nz as usize * width + nx as usize;
                if distances[next] < best_distance {
                    best_distance = distances[next];
                    best_direction = Vec2::new(dx as f32, dz as f32).normalize_or_zero();
                }
            }
            directions[index] = best_direction;
        }

        Self {
            min_x,
            min_z,
            width,
            height,
            surface_heights,
            directions,
        }
    }

    fn index_at(&self, x: f32, z: f32) -> usize {
        let cell_x = ((x - self.min_x) / GRID_SPACING)
            .round()
            .clamp(0.0, (self.width - 1) as f32) as usize;
        let cell_z = ((z - self.min_z) / GRID_SPACING)
            .round()
            .clamp(0.0, (self.height - 1) as f32) as usize;
        cell_z * self.width + cell_x
    }

    fn direction_at(&self, x: f32, z: f32) -> Vec2 {
        self.directions[self.index_at(x, z)]
    }

    fn height_at(&self, x: f32, z: f32) -> f32 {
        self.surface_heights[self.index_at(x, z)] + 0.035
    }
}

fn surface_height(world: &World, x: i32, z: i32) -> f32 {
    for y in (0..world.layer_height()).rev() {
        if world.get_block(BlockPos::new(x, y, z)) != BlockId::Air {
            return y as f32 + 1.0;
        }
    }
    0.0
}

/// Tempos separados para localizar o custo do campo vetorial e do movimento das entidades.
#[derive(Clone, Copy, Debug, Default)]
pub struct ZombieUpdateTimings {
    pub flow_field_build: Duration,
    pub movement: Duration,
}

/// Simulação compacta: os zumbis compartilham um único campo vetorial.
/// Não há pathfinding individual, física de colisão ou alocação por entidade na GPU.
pub struct ZombieSimulation {
    zombies: Vec<Zombie>,
    flow_field: FlowField,
    flow_refresh: Duration,
    last_target_cell: (i32, i32),
}

impl ZombieSimulation {
    pub fn new(world: &World, config: WorldConfig, target: Vec3, count: usize) -> Self {
        let count = count.min(MAX_ZOMBIES);
        let flow_field = FlowField::build(world, config, target);
        let mut zombies = Vec::with_capacity(count);
        let extent = ((config.chunk_radius * 2 + 1) * config.chunk_size) as f32 * 0.44;
        // Cada recriação da população usa uma sequência diferente de posições.
        let mut random = NEXT_SPAWN_SEED.fetch_add(0x9E37_79B9, Ordering::Relaxed);

        for index in 0..count {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let angle = (random as f32 / u32::MAX as f32) * TAU;
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let radial = extent * (0.55 + (random as f32 / u32::MAX as f32) * 0.4);
            let x = target.x + angle.cos() * radial;
            let z = target.z + angle.sin() * radial;
            let speed_variation = 0.85 + (index % 31) as f32 / 100.0;
            let y = flow_field.height_at(x, z);
            zombies.push(Zombie {
                position: Vec3::new(x, y, z),
                speed: ZOMBIE_SPEED * speed_variation,
            });
        }

        Self {
            zombies,
            flow_field,
            flow_refresh: Duration::ZERO,
            last_target_cell: (
                (target.x / GRID_SPACING).floor() as i32,
                (target.z / GRID_SPACING).floor() as i32,
            ),
        }
    }

    pub fn count(&self) -> usize {
        self.zombies.len()
    }

    pub fn update(&mut self, world: &World, config: WorldConfig, target: Vec3, delta_seconds: f32) {
        let _ = self.update_profiled(world, config, target, delta_seconds);
    }

    /// Atualiza o campo compartilhado quando necessário e move todas as entidades.
    /// A instrumentação é reutilizada pelo benchmark para separar os dois custos.
    pub fn update_profiled(
        &mut self,
        world: &World,
        config: WorldConfig,
        target: Vec3,
        delta_seconds: f32,
    ) -> ZombieUpdateTimings {
        self.flow_refresh = self
            .flow_refresh
            .saturating_add(Duration::from_secs_f32(delta_seconds.max(0.0)));
        let target_cell = (
            (target.x / GRID_SPACING).floor() as i32,
            (target.z / GRID_SPACING).floor() as i32,
        );

        let flow_field_build =
            if self.flow_refresh >= FLOW_REFRESH || target_cell != self.last_target_cell {
                let started = std::time::Instant::now();
                self.flow_field = FlowField::build(world, config, target);
                self.flow_refresh = Duration::ZERO;
                self.last_target_cell = target_cell;
                started.elapsed()
            } else {
                Duration::ZERO
            };

        let movement_started = std::time::Instant::now();
        for zombie in &mut self.zombies {
            let direction = self
                .flow_field
                .direction_at(zombie.position.x, zombie.position.z);
            zombie.position.x += direction.x * zombie.speed * delta_seconds;
            zombie.position.z += direction.y * zombie.speed * delta_seconds;
            zombie.position.y = self
                .flow_field
                .height_at(zombie.position.x, zombie.position.z);
        }

        ZombieUpdateTimings {
            flow_field_build,
            movement: movement_started.elapsed(),
        }
    }

    /// Memória aproximada das entidades, sem metadados do alocador.
    pub fn entity_memory_bytes(&self) -> usize {
        self.zombies.capacity() * std::mem::size_of::<Zombie>()
    }

    /// Memória aproximada dos vetores do Flow Field, sem metadados do alocador.
    pub fn flow_field_memory_bytes(&self) -> usize {
        self.flow_field.surface_heights.capacity() * std::mem::size_of::<f32>()
            + self.flow_field.directions.capacity() * std::mem::size_of::<Vec2>()
    }

    /// Memória aproximada dos dados próprios da simulação, sem o alocador.
    pub fn estimated_memory_bytes(&self) -> usize {
        self.entity_memory_bytes() + self.flow_field_memory_bytes()
    }

    pub fn flow_field_cell_count(&self) -> usize {
        self.flow_field.directions.len()
    }

    /// Converte todos os discos em uma única lista de triângulos para um único draw call.
    pub fn build_vertices(&self, output: &mut Vec<Vertex>) {
        output.clear();
        output.reserve(self.zombies.len() * DISC_SEGMENTS * 3);
        let green = [0.12, 0.88, 0.18];

        for zombie in &self.zombies {
            append_disc_vertices(output, zombie.position, ZOMBIE_RADIUS, green);
        }
    }
}

/// Acrescenta o disco azul escuro que representa o jogador ao mesmo lote gráfico.
pub fn append_player_disc(world: &World, target: Vec3, output: &mut Vec<Vertex>) {
    let x = target.x.floor() as i32;
    let z = target.z.floor() as i32;
    let center = Vec3::new(target.x, surface_height(world, x, z) + 0.06, target.z);
    append_disc_vertices(output, center, PLAYER_RADIUS, [0.025, 0.055, 0.22]);
}

fn append_disc_vertices(output: &mut Vec<Vertex>, center: Vec3, radius: f32, color: [f32; 3]) {
    for segment in 0..DISC_SEGMENTS {
        let angle_a = segment as f32 / DISC_SEGMENTS as f32 * TAU;
        let angle_b = (segment + 1) as f32 / DISC_SEGMENTS as f32 * TAU;
        let a = [
            center.x + angle_a.cos() * radius,
            center.y,
            center.z + angle_a.sin() * radius,
        ];
        let b = [
            center.x + angle_b.cos() * radius,
            center.y,
            center.z + angle_b.sin() * radius,
        ];
        let c = [center.x, center.y, center.z];
        // Ordem anti-horária vista de cima: normal voltada para +Y.
        output.push(Vertex::new(c, color));
        output.push(Vertex::new(b, color));
        output.push(Vertex::new(a, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::generate_world;

    #[test]
    fn flow_field_points_toward_its_target() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 2,
        };
        let world = generate_world(config);
        let target = Vec3::new(4.0, 1.0, 4.0);
        let field = FlowField::build(&world, config, target);
        let direction = field.direction_at(20.0, 20.0);

        assert!(direction.length_squared() > 0.9);
        assert!(direction.x < 0.0);
        assert!(direction.y < 0.0);
    }

    #[test]
    fn zombie_count_supports_ten_thousand_entities_and_batched_geometry() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let mut simulation =
            ZombieSimulation::new(&world, config, Vec3::new(4.0, 1.0, 4.0), 10_000);
        let mut vertices = Vec::new();
        simulation.build_vertices(&mut vertices);

        assert_eq!(simulation.count(), 10_000);
        assert_eq!(vertices.len(), 10_000 * DISC_SEGMENTS * 3);
        assert!(simulation.estimated_memory_bytes() >= 10_000 * 16);
        assert!(simulation.flow_field_cell_count() > 0);
    }

    #[test]
    fn rebuilding_population_spawns_zombies_at_new_positions() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let target = Vec3::new(4.0, 1.0, 4.0);
        let first = ZombieSimulation::new(&world, config, target, 8);
        let second = ZombieSimulation::new(&world, config, target, 8);
        let mut first_vertices = Vec::new();
        let mut second_vertices = Vec::new();
        first.build_vertices(&mut first_vertices);
        second.build_vertices(&mut second_vertices);

        assert!(
            first_vertices
                .iter()
                .zip(&second_vertices)
                .any(|(first, second)| first.position != second.position)
        );
    }

    #[test]
    fn player_disc_is_appended_as_a_dark_blue_single_batch() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let mut vertices = Vec::new();
        append_player_disc(&world, Vec3::new(4.0, 1.0, 4.0), &mut vertices);

        assert_eq!(vertices.len(), DISC_SEGMENTS * 3);
        assert!(
            vertices
                .iter()
                .all(|vertex| vertex.color == [0.025, 0.055, 0.22])
        );
    }
}
