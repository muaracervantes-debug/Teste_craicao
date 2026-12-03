# Roadmap do protótipo

## Funcionalidades implementadas

- [x] Projeto Rust com winit, wgpu e glam.
- [x] Janela e inicialização do renderer.
- [x] Coordenadas globais, coordenadas de chunk e coordenadas locais.
- [x] Conversões corretas em coordenadas negativas.
- [x] Armazenamento compacto de blocos.
- [x] Geração de 81 chunks com terreno plano.
- [x] Malha combinada por chunk.
- [x] Remoção de faces internas, inclusive entre chunks vizinhos.
- [x] Renderização com buffers reutilizáveis por chunk.
- [x] Câmera de inspeção e métricas básicas.
- [x] API lógica para alterar blocos em chunks carregados.
- [x] Benchmark de reconstrução de somente um chunk após alteração de bloco.
- [x] Benchmark de reconstrução do chunk alterado e dos vizinhos em uma alteração de fronteira.
- [x] Benchmark de atualizações em lote distribuídas por 16 chunks distintos, comparando chunks 8, 16 e 32.
- [x] Benchmark de construção e destruição de paredes em um chunk e atravessando fronteiras entre chunks.
- [x] Benchmark de sete perfis geométricos: plano, colinas, cristas íngremes, terraços, cavernas, blocos aleatórios e xadrez 3D.
- [x] Benchmark de streaming sob deslocamento rápido de quatro chunks por passo, comparando 1/2/4/8 workers, medindo fila/jobs ativos/cancelamentos/resultados obsoletos/latência e testando saturação controlada da fila limitada.
- [x] Benchmark de renderização offscreen com o renderer e shader do protótipo, variando o número de chunks e os algoritmos.
- [x] Teste prolongado de estabilidade com geração de regiões móveis, edição de blocos, reconstrução de malhas e amostragem de RAM.
- [x] Benchmark de geração paralela de chunks e reconstrução paralela de malhas com 1, 2, 4 e 8 threads.
- [x] Benchmark de construção de malhas com 1, 2, 4 e 8 threads, com comparação de aceleração e eficiência.
- [x] Benchmark headless de atualização CPU + GPU para os cenários parcial e de fronteira, incluindo criação de buffers e conclusão da transferência.
- [x] Benchmark de RAM residente por algoritmo, com processo isolado, leitura-base, pico, memória após liberar as malhas e capacidade dos buffers CPU.

## Entrega seguinte — Diagnóstico e validação

- [x] Medir separadamente geração do mundo, construção de malhas e upload para GPU.
- [x] Estimar memória dos blocos, das malhas em CPU e dos buffers de geometria na GPU.
- [x] Permitir alterar o raio do mundo pela variável de ambiente `CHUNK_RADIUS`.
- [x] Gerar executável Windows x64 e publicá-lo como artefato do GitHub Actions.
- [ ] Validar visualmente no Windows com GPU integrada e dedicada.
- [x] Adicionar visualização explícita das bordas dos chunks.
- [ ] Executar os benchmarks no hardware de destino e registrar os resultados reais.
- [ ] Validar o tempo de quadro offscreen contra uma sessão real com janela, HUD e VSync.

## Evolução posterior

- [x] Implementar Greedy Meshing experimental e testes de equivalência estrutural.
- [x] Implementar Binary Greedy Meshing experimental com máscaras u64 e comparação nos benchmarks CPU/GPU.
- [x] Implementar SBGM experimental com duas fatias rolantes, estado de execução O(S²), testes de cobertura de faces e comparação nos benchmarks CPU/GPU.
- [x] Adicionar script PowerShell para executar em sequência formatação, testes Rust, verificação de compilação, build Release e todos os benchmarks CPU/streaming/estabilidade/GPU, consolidando os resultados em um único JSON estruturado.
- [x] Gerenciamento de uma região de chunks centrada na câmera, com carregamento/descarregamento dinâmico e raio configurável.
- [x] Geração de dados CPU em pool fixo de workers com fila de solicitações/resultados e descarte de resultados obsoletos.
- [x] Persistência em arquivos versionados por chunk, com validação de cabeçalho/checksum e restauração de configuração/centro da região.
- [x] Terreno procedural determinístico por heightmap fractal (fBm), combinando elevações amplas, colinas e detalhes em múltiplas escalas; modo plano preservado como padrão.
- [x] Benchmarks CPU, atualização, paralelismo, RAM e GPU configuráveis para terreno plano ou procedural, com seed/altura registrados nos CSVs.
- [x] Normalizar as comparações de chunk 8, 16 e 32 para a mesma região física de 128 × 128 × altura, registrando dimensões e contagem real de chunks nos CSVs e no relatório JSON.
- [x] Recalcular somente o chunk carregado/descarregado e seus seis vizinhos imediatos para atualizar faces de fronteira.
- [ ] LOD e outras otimizações somente quando os benchmarks justificarem.
- [ ] Origem flutuante antes de ampliar o mundo para coordenadas muito distantes.
