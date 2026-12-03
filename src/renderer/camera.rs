use glam::{Mat4, Vec3, camera::rh};
use winit::keyboard::KeyCode;

use crate::{app::InputState, world::ChunkCoord};

/// Câmera orbital de inspeção. Não representa um personagem ou entidade do jogo.
#[derive(Debug)]
pub struct OrbitCamera {
    target: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::new(8.0, 0.5, 8.0),
            yaw: 0.72,
            pitch: 0.78,
            distance: 215.0,
        }
    }
}

impl OrbitCamera {
    pub fn target(&self) -> Vec3 {
        self.target
    }

    pub fn update(&mut self, input: &InputState, delta_seconds: f32) {
        let mut direction = Vec3::ZERO;

        let forward = Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos());
        let right = forward.cross(Vec3::Y).normalize_or_zero();

        if input.is_down(KeyCode::KeyW) || input.is_down(KeyCode::ArrowUp) {
            direction += forward;
        }
        if input.is_down(KeyCode::KeyS) || input.is_down(KeyCode::ArrowDown) {
            direction -= forward;
        }
        if input.is_down(KeyCode::KeyD) || input.is_down(KeyCode::ArrowRight) {
            direction += right;
        }
        if input.is_down(KeyCode::KeyA) || input.is_down(KeyCode::ArrowLeft) {
            direction -= right;
        }

        let fast = input.is_down(KeyCode::ShiftLeft) || input.is_down(KeyCode::ShiftRight);
        let speed = if fast { 100.0 } else { 45.0 };

        if direction.length_squared() > 0.0 {
            self.target += direction.normalize() * speed * delta_seconds;
        }

        let rotation_speed = 1.25 * delta_seconds;
        if input.is_down(KeyCode::KeyQ) {
            self.yaw -= rotation_speed;
        }
        if input.is_down(KeyCode::KeyE) {
            self.yaw += rotation_speed;
        }
    }

    /// Move o alvo horizontal para o centro de um chunk, preservando a altura.
    pub fn center_on_chunk(&mut self, coord: ChunkCoord, chunk_size: i32) {
        let half_size = chunk_size as f32 * 0.5;
        self.target.x = coord.x as f32 * chunk_size as f32 + half_size;
        self.target.z = coord.z as f32 * chunk_size as f32 + half_size;
    }

    /// Retorna o chunk horizontal que contém o alvo atual da câmera.
    pub fn target_chunk(&self, chunk_size: i32) -> ChunkCoord {
        let x = self.target.x.floor() as i32;
        let z = self.target.z.floor() as i32;
        ChunkCoord::new(x.div_euclid(chunk_size), 0, z.div_euclid(chunk_size))
    }

    pub fn zoom(&mut self, scroll_amount: f32) {
        self.distance = (self.distance * (-scroll_amount * 0.12).exp()).clamp(35.0, 700.0);
    }

    pub fn view_projection(&self, width: u32, height: u32) -> Mat4 {
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        let horizontal = self.pitch.cos() * self.distance;
        let camera_offset = Vec3::new(
            self.yaw.sin() * horizontal,
            self.pitch.sin() * self.distance,
            self.yaw.cos() * horizontal,
        );
        let eye = self.target + camera_offset;

        let view = rh::view::look_at_mat4(eye, self.target, Vec3::Y);
        // DirectX depth convention (0..1), compatible with WebGPU's NDC depth range.
        let projection =
            rh::proj::directx::perspective(50.0_f32.to_radians(), aspect, 0.1, 2_000.0);

        projection * view
    }
}
