use crate::world::{BlockId, BlockPos, World, WorldConfig};
use glam::{Vec2, Vec3};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    f32::consts::TAU,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

const GRID_SPACING: f32 = 4.0;
const SPATIAL_CELL_SIZE: f32 = 4.0;
const FLOW_REFRESH: Duration = Duration::from_millis(250);
const ZOMBIE_SPEED: f32 = 3.0;
const ZOMBIE_RADIUS: f32 = 0.42;
const COLLISION_RESPONSE_PER_60HZ_FRAME: f32 = 0.30;
const MAX_COLLISION_PUSH_SPEED: f32 = 7.2;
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
        let block = world.get_block(BlockPos::new(x, y, z));
        if block != BlockId::Air && block != BlockId::Wall {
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
    pub spatial_grid_build: Duration,
    pub collision: Duration,
    pub collision_candidate_pairs: usize,
    pub collision_overlapping_pairs: usize,
}

/// Métricas do estágio de colisão, que pode ser medido sem avançar a navegação.
#[derive(Clone, Copy, Debug, Default)]
pub struct ZombieCollisionTimings {
    pub spatial_grid_build: Duration,
    pub collision: Duration,
    pub candidate_pairs: usize,
    pub overlapping_pairs: usize,
    pub pressure_pairs: usize,
    pub obstacle_contacts: usize,
    pub solver_iterations: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollisionSolver {
    SoftRepulsion,
    Pbd { iterations: usize },
    Pressure,
    Hybrid { iterations: usize },
}
impl CollisionSolver {
    pub const ALL: [Self; 6] = [Self::SoftRepulsion, Self::Pbd { iterations: 1 }, Self::Pbd { iterations: 4 }, Self::Pbd { iterations: 8 }, Self::Pressure, Self::Hybrid { iterations: 3 }];
    pub const fn name(self) -> &'static str {
        match self { Self::SoftRepulsion => "soft_repulsion", Self::Pbd { .. } => "pbd", Self::Pressure => "pressure", Self::Hybrid { .. } => "hybrid_pbd_pressure" }
    }
}

/// Dados compactos de uma unidade enviados ao renderer como uma instância.
/// O layout é composto por sete f32 contíguos e ocupa 28 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ZombieRenderInstance {
    pub center: [f32; 3],
    pub radius: f32,
    pub color: [f32; 3],
}

impl ZombieRenderInstance {
    fn new(center: Vec3, radius: f32, color: [f32; 3]) -> Self {
        Self {
            center: center.to_array(),
            radius,
            color,
        }
    }
}

/// Grade uniforme 2D: células guardam índices no vetor contíguo de entidades.
struct SpatialGrid {
    min_x: f32,
    min_z: f32,
    width: usize,
    height: usize,
    cell_size: f32,
    cells: Vec<Vec<usize>>,
}

impl SpatialGrid {
    fn new(flow: &FlowField, cell_size: f32) -> Self {
        let cell_size = cell_size.max(0.1);
        let width = (((flow.width.saturating_sub(1)) as f32 * GRID_SPACING) / cell_size)
            .ceil() as usize
            + 1;
        let height = (((flow.height.saturating_sub(1)) as f32 * GRID_SPACING) / cell_size)
            .ceil() as usize
            + 1;

        Self {
            min_x: flow.min_x,
            min_z: flow.min_z,
            width,
            height,
            cell_size,
            cells: (0..width * height).map(|_| Vec::new()).collect(),
        }
    }

    fn reanchor(&mut self, flow: &FlowField) {
        self.min_x = flow.min_x;
        self.min_z = flow.min_z;
    }

    fn cell_coords(&self, x: f32, z: f32) -> (usize, usize) {
        let cx = ((x - self.min_x) / self.cell_size)
            .floor()
            .clamp(0.0, (self.width - 1) as f32) as usize;
        let cz = ((z - self.min_z) / self.cell_size)
            .floor()
            .clamp(0.0, (self.height - 1) as f32) as usize;
        (cx, cz)
    }

    fn rebuild(&mut self, zombies: &[Zombie]) {
        for cell in &mut self.cells {
            cell.clear();
        }
        for (index, zombie) in zombies.iter().enumerate() {
            let (x, z) = self.cell_coords(zombie.position.x, zombie.position.z);
            self.cells[z * self.width + x].push(index);
        }
    }

    fn count_nearby(&self, zombies: &[Zombie], position: Vec3, radius: f32) -> usize {
        if radius <= 0.0 {
            return 0;
        }

        let (min_x, min_z) = self.cell_coords(position.x - radius, position.z - radius);
        let (max_x, max_z) = self.cell_coords(position.x + radius, position.z + radius);
        let radius_squared = radius * radius;
        let mut count = 0;

        for z in min_z..=max_z {
            for x in min_x..=max_x {
                for &index in &self.cells[z * self.width + x] {
                    let delta = zombies[index].position - position;
                    if delta.x * delta.x + delta.z * delta.z <= radius_squared {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    /// Acumula repulsões entre pares próximos, processando cada par uma única vez.
    fn accumulate_collision_offsets(
        &self,
        zombies: &[Zombie],
        offsets: &mut [Vec2],
        response: f32,
    ) -> CollisionStats {
        offsets.fill(Vec2::ZERO);
        let mut stats = CollisionStats::default();

        // A busca considera todas as células que podem conter círculos em contato.
        // O semiplano orientado visita cada par de células exatamente uma vez, mesmo
        // quando o tamanho da célula é menor que o diâmetro do zumbi.
        let range = ((ZOMBIE_RADIUS * 2.0) / self.cell_size).ceil() as isize;

        for cell_z in 0..self.height {
            for cell_x in 0..self.width {
                let cell_index = cell_z * self.width + cell_x;
                let current = &self.cells[cell_index];

                for a in 0..current.len() {
                    for b in (a + 1)..current.len() {
                        accumulate_collision_pair(
                            zombies, offsets, current[a], current[b], response, &mut stats,
                        );
                    }
                }

                for dz in -range..=range {
                    for dx in -range..=range {
                        if dz < 0 || (dz == 0 && dx <= 0) {
                            continue;
                        }
                        let neighbor_x = cell_x as isize + dx;
                        let neighbor_z = cell_z as isize + dz;
                        if neighbor_x < 0
                            || neighbor_z < 0
                            || neighbor_x >= self.width as isize
                            || neighbor_z >= self.height as isize
                        {
                            continue;
                        }

                        let neighbor_index = neighbor_z as usize * self.width + neighbor_x as usize;
                        let neighbor = &self.cells[neighbor_index];
                        for &a in current {
                            for &b in neighbor {
                                accumulate_collision_pair(
                                    zombies, offsets, a, b, response, &mut stats,
                                );
                            }
                        }
                    }
                }
            }
        }

        stats
    }

    fn accumulate_pressure_offsets(&self, zombies: &[Zombie], offsets: &mut [Vec2], support_radius: f32, strength: f32) -> usize {
        offsets.fill(Vec2::ZERO);
        let range = (support_radius / self.cell_size).ceil() as isize;
        let radius_squared = support_radius * support_radius;
        let mut pairs = 0;
        for cz in 0..self.height { for cx in 0..self.width {
            let current = &self.cells[cz * self.width + cx];
            for dz in -range..=range { for dx in -range..=range {
                if dz < 0 || (dz == 0 && dx <= 0) { continue; }
                let nx = cx as isize + dx; let nz = cz as isize + dz;
                if nx < 0 || nz < 0 || nx >= self.width as isize || nz >= self.height as isize { continue; }
                let neighbor = &self.cells[nz as usize * self.width + nx as usize];
                for &a in current { for &b in neighbor {
                    pairs += accumulate_pressure_pair(zombies, offsets, a, b, radius_squared, support_radius, strength) as usize;
                }}
            }}
            for a in 0..current.len() { for b in a + 1..current.len() {
                pairs += accumulate_pressure_pair(zombies, offsets, current[a], current[b], radius_squared, support_radius, strength) as usize;
            }}
        }}
        pairs
    }

    fn memory_bytes(&self) -> usize {
        self.cells.capacity() * std::mem::size_of::<Vec<usize>>()
            + self
                .cells
                .iter()
                .map(|cell| cell.capacity() * std::mem::size_of::<usize>())
                .sum::<usize>()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct CollisionStats {
    candidate_pairs: usize,
    overlapping_pairs: usize,
}

fn accumulate_collision_pair(
    zombies: &[Zombie],
    offsets: &mut [Vec2],
    a: usize,
    b: usize,
    response: f32,
    stats: &mut CollisionStats,
) {
    stats.candidate_pairs += 1;

    let position_a = zombies[a].position;
    let position_b = zombies[b].position;
    let delta = Vec2::new(position_b.x - position_a.x, position_b.z - position_a.z);
    let distance_squared = delta.length_squared();
    let minimum_distance = ZOMBIE_RADIUS * 2.0;

    if distance_squared >= minimum_distance * minimum_distance {
        return;
    }

    stats.overlapping_pairs += 1;

    let (direction, distance) = if distance_squared > 1.0e-8 {
        let distance = distance_squared.sqrt();
        (delta / distance, distance)
    } else {
        // Evita NaN e escolhe uma direção determinística quando os centros coincidem.
        let direction = match (a.wrapping_mul(31).wrapping_add(b)) & 3 {
            0 => Vec2::X,
            1 => -Vec2::X,
            2 => Vec2::Y,
            _ => -Vec2::Y,
        };
        (direction, 0.0)
    };

    // Cada agente recebe metade de uma correção parcial; a separação ocorre suavemente
    // ao longo de vários quadros, sem teletransportar entidades em aglomerações densas.
    let overlap = minimum_distance - distance;
    let correction = direction * (overlap * response * 0.5);
    offsets[a] -= correction;
    offsets[b] += correction;
}

fn accumulate_pressure_pair(zombies: &[Zombie], offsets: &mut [Vec2], a: usize, b: usize, radius_squared: f32, support_radius: f32, strength: f32) -> bool {
    let pa = zombies[a].position; let pb = zombies[b].position;
    let delta = Vec2::new(pb.x - pa.x, pb.z - pa.z); let d2 = delta.length_squared();
    if d2 >= radius_squared { return false; }
    let (direction, distance) = if d2 > 1.0e-8 { let d = d2.sqrt(); (delta / d, d) } else {
        (match (a.wrapping_mul(31).wrapping_add(b)) & 3 { 0 => Vec2::X, 1 => -Vec2::X, 2 => Vec2::Y, _ => -Vec2::Y }, 0.0)
    };
    let weight = 1.0 - (distance / support_radius).clamp(0.0, 1.0);
    let correction = direction * (strength * weight * weight);
    offsets[a] -= correction; offsets[b] += correction; true
}

/// Projeta o círculo do agente para fora de blocos Wall no nível vertical ocupado.
fn resolve_wall_collision(world: &World, position: &mut Vec3) -> bool {
    let y = position.y.floor() as i32;
    let mut touched = false;

    // Reconsulta após cada projeção para não empurrar o agente para dentro do bloco vizinho.
    for _ in 0..4 {
        let mut moved = false;
        let min_x = (position.x - ZOMBIE_RADIUS).floor() as i32;
        let max_x = (position.x + ZOMBIE_RADIUS).floor() as i32;
        let min_z = (position.z - ZOMBIE_RADIUS).floor() as i32;
        let max_z = (position.z + ZOMBIE_RADIUS).floor() as i32;

        for z in min_z..=max_z {
            for x in min_x..=max_x {
                if world.get_block(BlockPos::new(x, y, z)) != BlockId::Wall { continue; }
                let qx = position.x.clamp(x as f32, x as f32 + 1.0);
                let qz = position.z.clamp(z as f32, z as f32 + 1.0);
                let delta = Vec2::new(position.x - qx, position.z - qz);
                let d2 = delta.length_squared();
                if d2 >= ZOMBIE_RADIUS * ZOMBIE_RADIUS { continue; }

                let (direction, penetration) = if d2 > 1.0e-8 {
                    let distance = d2.sqrt();
                    (delta / distance, ZOMBIE_RADIUS - distance)
                } else {
                    let edges = [
                        (position.x - x as f32, -Vec2::X, BlockPos::new(x - 1, y, z)),
                        (x as f32 + 1.0 - position.x, Vec2::X, BlockPos::new(x + 1, y, z)),
                        (position.z - z as f32, -Vec2::Y, BlockPos::new(x, y, z - 1)),
                        (z as f32 + 1.0 - position.z, Vec2::Y, BlockPos::new(x, y, z + 1)),
                    ];
                    let mut selected: Option<(f32, Vec2)> = None;
                    for (distance, direction, neighbor) in edges {
                        if world.get_block(neighbor) != BlockId::Wall
                            && selected.map_or(true, |(best, _)| distance < best)
                        {
                            selected = Some((distance, direction));
                        }
                    }
                    let (distance, direction) = selected.unwrap_or_else(|| {
                        let (distance, direction, _) = edges.into_iter()
                            .min_by(|left, right| left.0.total_cmp(&right.0)).unwrap();
                        (distance, direction)
                    });
                    (direction, ZOMBIE_RADIUS + distance)
                };
                position.x += direction.x * penetration;
                position.z += direction.y * penetration;
                moved = true;
                touched = true;
            }
        }
        if !moved { break; }
    }
    touched
}

/// Simulação compacta: os zumbis compartilham um único campo vetorial.
/// Não há pathfinding individual nem alocação por entidade na GPU; paredes usam projeção local.
pub struct ZombieSimulation {
    zombies: Vec<Zombie>,
    flow_field: FlowField,
    flow_refresh: Duration,
    last_target_cell: (i32, i32),
    spatial_grid: SpatialGrid,
    collision_offsets: Vec<Vec2>,
    pressure_offsets: Vec<Vec2>,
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

        Self::from_parts(flow_field, zombies, target)
    }

    /// Cria uma população nas posições informadas usando o tamanho padrão da grade.
    pub fn new_with_spawn_positions(
        world: &World,
        config: WorldConfig,
        target: Vec3,
        positions: &[Vec3],
    ) -> Self {
        Self::new_with_spawn_positions_and_grid_size(
            world, config, target, positions, SPATIAL_CELL_SIZE,
        )
    }

    /// Variante parametrizada usada para comparar tamanhos da grade espacial.
    pub fn new_with_spawn_positions_and_grid_size(
        world: &World,
        config: WorldConfig,
        target: Vec3,
        positions: &[Vec3],
        cell_size: f32,
    ) -> Self {
        let flow_field = FlowField::build(world, config, target);
        let zombies = positions
            .iter()
            .take(MAX_ZOMBIES)
            .enumerate()
            .map(|(index, position)| Zombie {
                position: Vec3::new(
                    position.x,
                    flow_field.height_at(position.x, position.z),
                    position.z,
                ),
                speed: ZOMBIE_SPEED * (0.85 + (index % 31) as f32 / 100.0),
            })
            .collect();

        Self::from_parts_with_grid_size(flow_field, zombies, target, cell_size)
    }

    fn from_parts(flow_field: FlowField, zombies: Vec<Zombie>, target: Vec3) -> Self {
        Self::from_parts_with_grid_size(flow_field, zombies, target, SPATIAL_CELL_SIZE)
    }

    fn from_parts_with_grid_size(
        flow_field: FlowField,
        zombies: Vec<Zombie>,
        target: Vec3,
        cell_size: f32,
    ) -> Self {
        let mut spatial_grid = SpatialGrid::new(&flow_field, cell_size);
        spatial_grid.rebuild(&zombies);
        let collision_offsets = vec![Vec2::ZERO; zombies.len()];
        let pressure_offsets = vec![Vec2::ZERO; zombies.len()];

        Self {
            zombies,
            spatial_grid,
            collision_offsets,
            pressure_offsets,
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
                self.spatial_grid.reanchor(&self.flow_field);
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

        let movement = movement_started.elapsed();

        let collision_timings = self.update_collisions_internal(Some(world), delta_seconds, CollisionSolver::Hybrid { iterations: 3 }, false);

        ZombieUpdateTimings {
            flow_field_build,
            movement,
            spatial_grid_build: collision_timings.spatial_grid_build,
            collision: collision_timings.collision,
            collision_candidate_pairs: collision_timings.candidate_pairs,
            collision_overlapping_pairs: collision_timings.overlapping_pairs,
        }
    }

    pub fn update_collisions_profiled(&mut self, delta_seconds: f32) -> ZombieCollisionTimings {
        self.update_collisions_with_solver_profiled(None, delta_seconds, CollisionSolver::SoftRepulsion)
    }

    /// Resolve colisões entre agentes e com blocos Wall, quando o mundo é fornecido.
    pub fn update_collisions_with_solver_profiled(&mut self, world: Option<&World>, delta_seconds: f32, solver: CollisionSolver) -> ZombieCollisionTimings {
        self.update_collisions_internal(world, delta_seconds, solver, true)
    }

    fn update_collisions_internal(&mut self, world: Option<&World>, delta_seconds: f32, solver: CollisionSolver, measure_residual: bool) -> ZombieCollisionTimings {
        let mut grid_time = Duration::ZERO;
        let mut collision_time = Duration::ZERO;
        let mut candidate_pairs = 0;
        let mut overlaps_before_resolution = 0;
        let mut pressure_pairs = 0;
        let mut obstacle_contacts = 0;
        let iterations = match solver { CollisionSolver::Pbd { iterations } | CollisionSolver::Hybrid { iterations } => iterations.clamp(1, 8), _ => 1 };
        let frame_scale = (delta_seconds.max(0.0) * 60.0).clamp(0.0, 4.0);
        let max_push_per_iteration = MAX_COLLISION_PUSH_SPEED * delta_seconds.max(0.0) / iterations as f32;

        for _ in 0..iterations {
            let grid_started = std::time::Instant::now();
            self.spatial_grid.rebuild(&self.zombies);
            grid_time += grid_started.elapsed();
            let solve_started = std::time::Instant::now();
            self.collision_offsets.fill(Vec2::ZERO);
            match solver {
                CollisionSolver::SoftRepulsion => {
                    let response = 1.0 - (1.0 - COLLISION_RESPONSE_PER_60HZ_FRAME).powf(frame_scale);
                    let stats = self.spatial_grid.accumulate_collision_offsets(&self.zombies, &mut self.collision_offsets, response);
                    candidate_pairs += stats.candidate_pairs;
                    overlaps_before_resolution = stats.overlapping_pairs;
                }
                CollisionSolver::Pbd { .. } => {
                    let stats = self.spatial_grid.accumulate_collision_offsets(&self.zombies, &mut self.collision_offsets, 0.82);
                    candidate_pairs += stats.candidate_pairs;
                    overlaps_before_resolution = stats.overlapping_pairs;
                }
                CollisionSolver::Pressure => {
                    pressure_pairs += self.spatial_grid.accumulate_pressure_offsets(&self.zombies, &mut self.collision_offsets, ZOMBIE_RADIUS * 3.0, 0.035 * frame_scale);
                }
                CollisionSolver::Hybrid { .. } => {
                    pressure_pairs += self.spatial_grid.accumulate_pressure_offsets(&self.zombies, &mut self.pressure_offsets, ZOMBIE_RADIUS * 3.0, 0.025 * frame_scale);
                    let stats = self.spatial_grid.accumulate_collision_offsets(&self.zombies, &mut self.collision_offsets, 0.82);
                    candidate_pairs += stats.candidate_pairs;
                    overlaps_before_resolution = stats.overlapping_pairs;
                    for (offset, pressure) in self.collision_offsets.iter_mut().zip(&self.pressure_offsets) { *offset += *pressure; }
                }
            }
            for (zombie, offset) in self.zombies.iter_mut().zip(&mut self.collision_offsets) {
                let length = offset.length();
                if length > max_push_per_iteration && length > 0.0 { *offset *= max_push_per_iteration / length; }
                zombie.position.x += offset.x; zombie.position.z += offset.y;
                if let Some(world) = world { if resolve_wall_collision(world, &mut zombie.position) { obstacle_contacts += 1; } }
                zombie.position.y = self.flow_field.height_at(zombie.position.x, zombie.position.z);
                *offset = Vec2::ZERO;
            }
            self.pressure_offsets.fill(Vec2::ZERO);
            collision_time += solve_started.elapsed();
        }
        let final_grid_started = std::time::Instant::now();
        self.spatial_grid.rebuild(&self.zombies);
        grid_time += final_grid_started.elapsed();
        let overlapping_pairs = if measure_residual {
            let residual = self.spatial_grid.accumulate_collision_offsets(&self.zombies, &mut self.collision_offsets, 0.0);
            self.collision_offsets.fill(Vec2::ZERO);
            residual.overlapping_pairs
        } else {
            overlaps_before_resolution
        };
        ZombieCollisionTimings {
            spatial_grid_build: grid_time,
            collision: collision_time,
            candidate_pairs,
            overlapping_pairs,
            pressure_pairs,
            obstacle_contacts,
            solver_iterations: iterations,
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
        self.entity_memory_bytes()
            + self.flow_field_memory_bytes()
            + self.spatial_grid.memory_bytes()
            + self.collision_offsets.capacity() * std::mem::size_of::<Vec2>()
            + self.pressure_offsets.capacity() * std::mem::size_of::<Vec2>()
    }

    pub fn flow_field_cell_count(&self) -> usize {
        self.flow_field.directions.len()
    }

    pub fn count_nearby(&self, position: Vec3, radius: f32) -> usize {
        self.spatial_grid
            .count_nearby(&self.zombies, position, radius)
    }

    /// Monta um registro compacto por entidade; a geometria do quad é gerada pela GPU.
    pub fn build_render_instances(&self, output: &mut Vec<ZombieRenderInstance>) {
        output.clear();
        output.reserve(self.zombies.len());
        let green = [0.12, 0.88, 0.18];

        output.extend(
            self.zombies
                .iter()
                .map(|zombie| ZombieRenderInstance::new(zombie.position, ZOMBIE_RADIUS, green)),
        );
    }
}

/// Acrescenta o marcador azul-escuro do jogador ao mesmo lote de instâncias.
pub fn append_player_instance(world: &World, target: Vec3, output: &mut Vec<ZombieRenderInstance>) {
    let x = target.x.floor() as i32;
    let z = target.z.floor() as i32;
    let center = Vec3::new(target.x, surface_height(world, x, z) + 0.06, target.z);
    output.push(ZombieRenderInstance::new(
        center,
        PLAYER_RADIUS,
        [0.025, 0.055, 0.22],
    ));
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
    fn zombie_count_supports_ten_thousand_entities_and_compact_instances() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let mut simulation =
            ZombieSimulation::new(&world, config, Vec3::new(4.0, 1.0, 4.0), 10_000);
        let mut instances = Vec::new();
        simulation.build_render_instances(&mut instances);

        assert_eq!(simulation.count(), 10_000);
        assert_eq!(instances.len(), 10_000);
        assert_eq!(std::mem::size_of::<ZombieRenderInstance>(), 28);
        assert_eq!(
            instances.len() * std::mem::size_of::<ZombieRenderInstance>(),
            280_000
        );
        assert!(simulation.estimated_memory_bytes() >= 10_000 * 16);
        assert!(simulation.flow_field_cell_count() > 0);
        assert_eq!(simulation.count_nearby(Vec3::ZERO, 100_000.0), 10_000);
    }

    #[test]
    fn custom_spawn_positions_are_used_and_limited() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 2,
        };
        let world = generate_world(config);
        let positions = [Vec3::new(2.0, 99.0, 3.0), Vec3::new(8.0, 99.0, 9.0)];
        let simulation =
            ZombieSimulation::new_with_spawn_positions(&world, config, Vec3::ZERO, &positions);

        assert_eq!(simulation.count(), 2);
        assert_eq!(simulation.zombies[0].position.x, 2.0);
        assert_eq!(simulation.zombies[0].position.z, 3.0);
        assert_ne!(simulation.zombies[0].position.y, 99.0);
        assert_eq!(simulation.zombies[1].position.x, 8.0);
    }

    #[test]
    fn circle_collision_pushes_overlapping_zombies_apart_smoothly() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 2,
        };
        let world = generate_world(config);
        let mut simulation = ZombieSimulation::new(&world, config, Vec3::new(4.0, 1.0, 4.0), 2);

        simulation.zombies[0].position = Vec3::new(3.9, 1.0, 2.0);
        simulation.zombies[1].position = Vec3::new(4.1, 1.0, 2.0);
        simulation.spatial_grid.rebuild(&simulation.zombies);

        let before = simulation.zombies[1].position.x - simulation.zombies[0].position.x;
        let stats = simulation.spatial_grid.accumulate_collision_offsets(
            &simulation.zombies,
            &mut simulation.collision_offsets,
            COLLISION_RESPONSE_PER_60HZ_FRAME,
        );
        for (zombie, offset) in simulation
            .zombies
            .iter_mut()
            .zip(simulation.collision_offsets.iter_mut())
        {
            zombie.position.x += offset.x;
            zombie.position.z += offset.y;
            *offset = Vec2::ZERO;
        }
        let after = simulation.zombies[1].position.x - simulation.zombies[0].position.x;

        assert_eq!(stats.candidate_pairs, 1);
        assert_eq!(stats.overlapping_pairs, 1);
        assert!(after > before);
        assert!(after < ZOMBIE_RADIUS * 2.0);
    }

    #[test]
    fn coincident_zombies_receive_finite_opposite_pushes() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 2,
        };
        let world = generate_world(config);
        let mut simulation = ZombieSimulation::new(&world, config, Vec3::new(4.0, 1.0, 4.0), 2);

        simulation.zombies[0].position = Vec3::new(2.0, 1.0, 2.0);
        simulation.zombies[1].position = Vec3::new(2.0, 1.0, 2.0);
        simulation.spatial_grid.rebuild(&simulation.zombies);

        let stats = simulation.spatial_grid.accumulate_collision_offsets(
            &simulation.zombies,
            &mut simulation.collision_offsets,
            COLLISION_RESPONSE_PER_60HZ_FRAME,
        );

        assert_eq!(stats.overlapping_pairs, 1);
        assert!(simulation.collision_offsets[0].is_finite());
        assert!(simulation.collision_offsets[1].is_finite());
        assert_eq!(
            simulation.collision_offsets[0] + simulation.collision_offsets[1],
            Vec2::ZERO
        );
    }

    #[test]
    fn spatial_grid_matches_exact_radius_scan() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 2,
        };
        let world = generate_world(config);
        let simulation = ZombieSimulation::new(&world, config, Vec3::new(4.0, 1.0, 4.0), 100);
        let position = Vec3::new(4.0, 0.0, 4.0);
        let expected = simulation
            .zombies
            .iter()
            .filter(|zombie| {
                let dx = zombie.position.x - position.x;
                let dz = zombie.position.z - position.z;
                dx * dx + dz * dz <= 64.0
            })
            .count();
        assert_eq!(simulation.count_nearby(position, 8.0), expected);
        assert_eq!(simulation.count_nearby(position, 0.0), 0);
    }

    #[test]
    fn spatial_grid_cell_sizes_find_every_overlapping_pair_once() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 2,
        };
        let world = generate_world(config);
        let positions: Vec<Vec3> = (0..120)
            .map(|index| {
                let x = ((index * 37) % 29) as f32 * 0.31 - 4.0;
                let z = ((index * 53) % 31) as f32 * 0.29 - 4.0;
                Vec3::new(x, 0.0, z)
            })
            .collect();

        let expected_overlaps = positions
            .iter()
            .enumerate()
            .map(|(a, first)| {
                positions.iter().skip(a + 1).filter(|second| {
                    let dx = first.x - second.x;
                    let dz = first.z - second.z;
                    dx * dx + dz * dz < (ZOMBIE_RADIUS * 2.0).powi(2)
                }).count()
            })
            .sum::<usize>();

        for cell_size in [0.5, 0.84, 1.0, 2.0, 4.0] {
            let mut simulation = ZombieSimulation::new_with_spawn_positions_and_grid_size(
                &world, config, Vec3::ZERO, &positions, cell_size,
            );
            let stats = simulation.spatial_grid.accumulate_collision_offsets(
                &simulation.zombies,
                &mut simulation.collision_offsets,
                0.0,
            );

            assert_eq!(
                stats.overlapping_pairs, expected_overlaps,
                "tamanho da célula {cell_size} perdeu ou duplicou pares"
            );
            assert!(stats.candidate_pairs >= stats.overlapping_pairs);
        }
    }

    #[test]
    fn pbd_multiple_iterations_reduce_dense_crowd_overlaps() {
        let config = WorldConfig { chunk_size: 8, layer_height: 4, chunk_radius: 2 };
        let world = generate_world(config);
        let positions: Vec<Vec3> = (0..40).map(|i| Vec3::new(2.0 + (i % 5) as f32 * 0.12, 0.0, 2.0 + (i / 5) as f32 * 0.12)).collect();
        let mut one = ZombieSimulation::new_with_spawn_positions(&world, config, Vec3::ZERO, &positions);
        let mut four = ZombieSimulation::new_with_spawn_positions(&world, config, Vec3::ZERO, &positions);
        let a = one.update_collisions_with_solver_profiled(None, 1.0/60.0, CollisionSolver::Pbd { iterations: 1 });
        let b = four.update_collisions_with_solver_profiled(None, 1.0/60.0, CollisionSolver::Pbd { iterations: 4 });
        assert!(b.overlapping_pairs <= b.candidate_pairs);
        assert_eq!(b.solver_iterations, 4);
        assert!(four.zombies.iter().all(|zombie| zombie.position.is_finite()));
        assert!(a.solver_iterations < b.solver_iterations);
    }

    #[test]
    fn pressure_solver_keeps_dense_agents_finite() {
        let config = WorldConfig { chunk_size: 8, layer_height: 4, chunk_radius: 2 };
        let world = generate_world(config);
        let positions: Vec<Vec3> = (0..64).map(|i| Vec3::new(3.0 + (i % 8) as f32 * 0.08, 0.0, 3.0 + (i / 8) as f32 * 0.08)).collect();
        let mut simulation = ZombieSimulation::new_with_spawn_positions(&world, config, Vec3::ZERO, &positions);
        let stats = simulation.update_collisions_with_solver_profiled(None, 1.0/60.0, CollisionSolver::Pressure);
        assert!(stats.pressure_pairs > 0);
        assert!(simulation.zombies.iter().all(|z| z.position.is_finite()));
    }

    #[test]
    fn wall_block_pushes_zombie_out_and_does_not_change_ground_height() {
        let config = WorldConfig { chunk_size: 8, layer_height: 4, chunk_radius: 2 };
        let mut world = generate_world(config);
        assert!(world.set_block(BlockPos::new(3, 1, 3), BlockId::Wall));
        let positions = [Vec3::new(3.5, 0.0, 3.5)];
        let mut simulation = ZombieSimulation::new_with_spawn_positions(&world, config, Vec3::ZERO, &positions);
        let original_y = simulation.zombies[0].position.y;
        let stats = simulation.update_collisions_with_solver_profiled(Some(&world), 1.0/60.0, CollisionSolver::Pbd { iterations: 2 });
        let p = simulation.zombies[0].position;
        assert!(stats.obstacle_contacts > 0);
        assert!(Vec2::new(p.x - 3.5, p.z - 3.5).length() >= ZOMBIE_RADIUS - 1.0e-3);
        assert_eq!(p.y, original_y);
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
        let mut first_instances = Vec::new();
        let mut second_instances = Vec::new();
        first.build_render_instances(&mut first_instances);
        second.build_render_instances(&mut second_instances);

        assert!(
            first_instances
                .iter()
                .zip(&second_instances)
                .any(|(first, second)| first.center != second.center)
        );
    }

    #[test]
    fn player_marker_is_appended_as_a_dark_blue_instance() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let mut instances = Vec::new();
        append_player_instance(&world, Vec3::new(4.0, 1.0, 4.0), &mut instances);

        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].radius, PLAYER_RADIUS);
        assert_eq!(instances[0].color, [0.025, 0.055, 0.22]);
    }
}
