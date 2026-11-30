# Roadmap do protótipo

## Entrega atual — Mundo plano estático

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

## Próxima entrega — Validação e diagnóstico

- [ ] Executar e validar no Windows com GPU integrada e dedicada.
- [ ] Comparar tempo de geração, malhas e renderização em diferentes áreas.
- [ ] Adicionar visualização explícita das bordas dos chunks.
- [ ] Medir memória de CPU e GPU.
- [ ] Avaliar Greedy Meshing com os dados de benchmark.

## Evolução posterior

- [ ] Gerenciamento de chunks em regiões maiores.
- [ ] Carregamento e descarregamento dinâmico.
- [ ] Geração em workers com fila de resultados.
- [ ] Persistência das alterações.
- [ ] Terreno com diferentes alturas.
- [ ] Recalcular somente chunks afetados por mudanças.
- [ ] LOD e outras otimizações somente quando os benchmarks justificarem.
