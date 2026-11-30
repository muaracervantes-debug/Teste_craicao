/// Monta o título da janela com métricas simples para os testes iniciais.
pub fn window_title(fps: f32, frame_ms: f32, chunks: usize, triangles: usize) -> String {
    format!(
        "Teste_craicao | {:.0} FPS | {:.2} ms | {} chunks | {} triangulos",
        fps, frame_ms, chunks, triangles
    )
}
