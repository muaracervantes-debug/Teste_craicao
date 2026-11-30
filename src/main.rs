mod app;
mod debug;
mod mesh;
mod renderer;
mod world;

use winit::event_loop::{ControlFlow, EventLoop};

fn main() {
    let event_loop = EventLoop::new().expect("Não foi possível criar o event loop.");
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = app::App::default();
    event_loop
        .run_app(&mut app)
        .expect("O event loop terminou com erro.");
}
