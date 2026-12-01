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

## Entrega seguinte — Diagnóstico e validação

- [x] Medir separadamente geração do mundo, construção de malhas e upload para GPU.
- [x] Estimar memória dos blocos, das malhas em CPU e dos buffers de geometria na GPU.
- [x] Permitir alterar o raio do mundo pela variável de ambiente `CHUNK_RADIUS`.
- [x] Gerar executável Windows x64 e publicá-lo como artefato do GitHub Actions.
- [ ] Validar visualmente no Windows com GPU integrada e dedicada.
- [x] Adicionar visualização explícita das bordas dos chunks.
- [ ] Executar o benchmark no hardware de destino e registrar os resultados reais.

## Evolução posterior

- [x] Implementar Greedy Meshing experimental e testes de equivalência estrutural.
- [ ] Gerenciamento de chunks em regiões maiores.
- [ ] Carregamento e descarregamento dinâmico.
- [ ] Geração em workers com fila de resultados.
- [ ] Persistência das alterações.
- [x] Terreno com diferentes alturas por heightmap determinístico, mantendo o modo plano como padrão.
- [ ] Recalcular somente chunks afetados por mudanças.
- [ ] LOD e outras otimizações somente quando os benchmarks justificarem.
