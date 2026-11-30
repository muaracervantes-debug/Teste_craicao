# Teste_craicao — protótipo de mundo em chunks

Protótipo técnico independente para validar o sistema de mundo do jogo de sobrevivência e construção. A primeira versão renderiza um terreno plano dividido em chunks, sem jogador, inimigos, construções ou mecânicas de gameplay.

## Tecnologias

- Rust 2024 (MSRV 1.87)
- winit 0.30 — janela e eventos
- wgpu 30 — renderização 3D
- glam 0.34 — matemática
- Cargo — dependências e compilação

## Executar

É necessário ter uma instalação estável do Rust compatível com a versão mínima indicada no Cargo.toml.

```bash
cargo run --release
```

Executar os testes:

```bash
cargo test
```

### Diagnóstico e comparação de tamanhos

Ao iniciar, o programa imprime no terminal o tempo de geração do mundo, construção das malhas e upload dos buffers, além de estimativas de memória para blocos, malhas em CPU e buffers de geometria na GPU.

O tamanho da região pode ser alterado pela variável de ambiente `CHUNK_RADIUS`. O valor padrão é 4 (9 × 9 chunks). Por exemplo, no PowerShell:

```powershell
$env:CHUNK_RADIUS = "8"
cargo run --release
```

Isso gera uma região de 17 × 17 chunks. O valor aceito é limitado entre 0 e 32. Para comparar resultados, mantenha a mesma configuração de hardware e execute cada tamanho mais de uma vez.

Verificar a formatação:

```bash
cargo fmt --all -- --check
```

## O que aparece na janela

O protótipo gera uma região de **9 × 9 chunks (81 chunks)**. Cada chunk mede **16 × 16 × 16 blocos** e contém uma única camada horizontal de blocos de terreno em Y = 0. A superfície total possui 144 × 144 posições de bloco.

A janela mostra a região em perspectiva 3D. O título exibe FPS, tempo de quadro, quantidade de chunks enviados à GPU e quantidade de triângulos.

### Controles da câmera de inspeção

| Controle | Ação |
|---|---|
| W / A / S / D ou setas | Deslocar a área observada |
| Q / E | Girar a câmera |
| Scroll do mouse | Aproximar ou afastar |
| Shift | Aumentar a velocidade de deslocamento |
| Esc | Fechar |

Não existe personagem no mundo: os controles movem somente a câmera de inspeção.

## Arquitetura

- `src/world`: coordenadas, blocos, chunks, gerenciador do mundo e geração plana.
- `src/mesh`: construção de malhas e definição dos vértices.
- `src/renderer`: câmera, pipeline wgpu e buffers por chunk.
- `src/app`: inicialização, janela, entrada e ciclo principal.
- `src/debug`: métricas apresentadas no título da janela.
- `src/shaders`: shader WGSL do terreno.
- `docs/ARCHITECTURE.md`: decisões técnicas da implementação.
- `docs/ROADMAP.md`: próximas etapas.

Cada chunk armazena seus blocos em memória contígua. A malha é combinada por chunk e descarta faces que encostam em blocos sólidos, consultando também os chunks vizinhos. Todos os chunks compartilham o mesmo pipeline e shader.

## Escopo atual e próximos passos

A região é estática nesta entrega. Ainda não há streaming, persistência, edição de blocos, visualização das bordas dos chunks, Greedy Meshing, LOD ou geração procedural de relevo. As métricas de memória são estimativas dos dados de blocos e dos buffers de geometria; não representam o consumo total do processo nem o uso total da GPU.

Em cada execução do workflow do GitHub Actions é publicado o executável Windows x64 como artefato `teste-craicao-windows-x64`, disponível por 14 dias na página da execução.

Consulte `docs/ROADMAP.md` para acompanhar a evolução.