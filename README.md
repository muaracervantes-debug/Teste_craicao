# Teste_craicao — protótipo de mundo em chunks

Protótipo técnico independente para validar geração, armazenamento, malhagem e renderização de um mundo 3D dividido em chunks, além de simulação de hordas com navegação compartilhada por Flow Field. Inclui um marcador visual simples para representar o jogador, mas ainda não há controle independente do personagem nem combate.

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
cargo test --all-targets
```

## Simulação de zumbis

A janela inicia com 500 zumbis (discos verdes horizontais) seguindo o centro da câmera por um Flow Field compartilhado. O campo é recalculado a cada 250 ms em uma grade com resolução de 4 blocos; a busca usa Dijkstra com custo adicional para mudanças de altura do terreno. Os agentes consultam o vetor local e avançam sem pathfinding individual. A simulação em execução mantém a repulsão suave como referência até que os benchmarks indiquem um solver melhor. PBD iterativo e pressão local inspirada em SPH estão disponíveis para comparação no benchmark; a grade espacial continua usando 4 blocos como padrão. Blocos Wall recebem projeção círculo–AABB no plano XZ, embora ainda não alterem o Flow Field. A renderização usa instancing: cada zumbi ocupa um registro de 28 bytes em um buffer de instâncias, enquanto o shader gera um quad reutilizado e recorta os pixels fora do círculo. A população inteira e o marcador azul-escuro do jogador são desenhados em uma chamada instanciada, sem gerar 36 vértices na CPU para cada zumbi. Ainda não há Sprite Atlas ou texturas de animação; os discos verdes e azul-escuro são mantidos como teste de desempenho. A quantidade pode ser alterada por `ZOMBIE_COUNT` (limite de 10.000) ou diretamente no menu de pausa.

```powershell
$env:ZOMBIE_COUNT = "1000"
cargo run --release
```

No menu aberto por **Esc**, digite a nova quantidade no campo **QUANTIDADE DE ZUMBIS** e pressione **Enter** ou **APLICAR**. A população anterior é descartada e uma população inteiramente nova é criada. O valor aceita de 0 a 10.000. Use **Tab** para alternar entre os campos. O botão **MOSTRAR GRADE DE CHUNKS** liga ou desliga imediatamente as linhas amarelas que delimitam os chunks.

### Colisão circular dos zumbis

Os zumbis são aproximados por círculos no plano XZ. A grade espacial seleciona pares candidatos sem duplicação. O PBD aplica correções posicionais simétricas em várias iterações, enquanto a pressão local adiciona separação gradual entre vizinhos em um raio de suporte de três diâmetros. A atualização de referência continua usando repulsão suave; o benchmark compara os métodos PBD e pressão antes de qualquer troca do solver padrão. Blocos Wall são tratados como AABBs unitários e projetam os agentes para fora quando há interseção. O benchmark registra separadamente o custo da grade e do solver, além de sobreposições residuais e eventos de contato com paredes.

### Cenários do benchmark de colisão

O comando `cargo run --release -- --benchmark-zombies --repeats 5` executa três distribuições com 100, 1.000 e 10.000 zumbis: `distributed_map` espalha os agentes em uma grade uniforme por toda a região; `shared_destination` coloca a população em um anel e simula todos seguindo o mesmo alvo central; `narrow_passage` concentra os agentes em uma faixa sintética de 0,6 bloco de largura. O teste de passagem estreita mede uma configuração espacial de pressão; não simula paredes nem pathfinding por corredor, pois esses sistemas ainda não fazem parte desta etapa. Para distribuições estáticas, cada amostra recria a mesma posição inicial antes de medir uma resolução de colisão; no cenário de destino compartilhado, a população avança por 30 quadros. O CSV contém o nome do cenário, quantidade de amostras de colisão, pares candidatos/sobrepostos, tempo de reconstrução da grade, tempo da colisão, além das medidas de upload e renderização offscreen. Cada cenário gera uma linha por tamanho de população.

### Comparação de tamanhos da grade espacial

Para descobrir se células menores reduzem candidatos sem tornar a reconstrução da grade cara demais, execute:

```powershell
cargo run --release -- --benchmark-zombie-grid --repeats 10
```

O teste compara células de **0,5; 0,84; 1; 2 e 4 blocos** nos três cenários anteriores e nas populações de 100, 1.000 e 10.000 agentes. O resultado é salvo em `benchmark_zombie_grid.csv`. Cada amostra começa com as mesmas posições determinísticas e mede a reconstrução da grade, a resolução de colisões, os pares candidatos, os pares realmente sobrepostos e a memória estimada da simulação.

A busca de vizinhos adapta seu raio ao tamanho da célula: quando a célula é menor que o diâmetro do zumbi, mais anéis de células são consultados. Isso é necessário para não perder colisões entre agentes separados por mais de uma célula. Um teste automatizado compara a quantidade de pares sobrepostos com uma varredura exata de todos os pares para os cinco tamanhos.

Esse benchmark isola a grade e a colisão; não mede movimento, Flow Field, paredes ou renderização. Não altere o tamanho padrão usado pelo jogo com base em uma única execução: compare os CSVs em Release, nas mesmas condições, e escolha considerando tempo, p95, quantidade de candidatos e memória.

### Benchmark dedicado de zumbis

```powershell
cargo run --release -- --benchmark-zombies --repeats 5
```

Esse benchmark executa cenários separados com 100, 1.000 e 10.000 zumbis e grava os resultados em **`benchmark_zombies.csv`**, sem misturá-los aos benchmarks de chunks. Ele gera um mundo de referência, cria cada população e mede 30 quadros simulados por cenário.

O CSV registra, entre outras métricas:

- Tempo de criação da população, incluindo a construção inicial do Flow Field.
- Tempo de reconstrução periódica do Flow Field.
- Tempo mediano, p95 e máximo do movimento dos zumbis; também calcula nanossegundos por zumbi.
- Tempo de montagem das instâncias na CPU, quantidade de instâncias e bytes/capacidade do vetor compacto (28 bytes por instância).
- Tempo de criação/crescimento do buffer GPU, tempo de enfileiramento do upload e tempo até a fila concluir.
- Tempo mediano e p95 da renderização offscreen dos discos instanciados, além de FPS equivalente.
- Adaptador/backend gráfico e uma leitura de RAM residente do processo ao final de cada cenário.

A renderização offscreen mede o lote de zumbis sem janela, VSync, HUD ou apresentação. Portanto, o FPS equivalente não é o FPS real do jogo. A coluna de RAM é uma leitura pontual, não um pico monitorado. Execute em Release e mantenha as mesmas condições entre comparações. O benchmark requer um adaptador wgpu funcional. Esse comando é independente e não faz parte de `--benchmark-all` ou de `test-all.ps1`.

## Configurações de execução

O raio inicial da região pode ser definido por `CHUNK_RADIUS`. O padrão é 4 (9 × 9 chunks). No PowerShell:

```powershell
$env:CHUNK_RADIUS = "8"
cargo run --release
```

O menu de pausa abre com **Esc**. Ele permite alterar a altura máxima/espessura do terreno, o tamanho dos chunks, o raio horizontal e a quantidade de zumbis; também oferece a opção de mostrar/ocultar a grade dos chunks. **Enter** ou **APLICAR** confirma os campos numéricos e **Esc** retoma a inspeção.

O terreno plano é o padrão. Para gerar um relevo procedural determinístico, o modo `heightmap` combina ruído de valor fractal (fBm) em três escalas: elevações amplas (192 blocos, 4 oitavas), colinas (48 blocos, 4 oitavas) e detalhes (16 blocos, 3 oitavas). Cada oitava reduz a escala e a amplitude pela metade; as três camadas são combinadas com pesos de 45%, 40% e 15%. `TERRAIN_SEED` controla o resultado; a mesma seed e as mesmas coordenadas globais sempre produzem as mesmas alturas, inclusive nas fronteiras entre chunks. O valor `procedural` também pode ser usado como alias de `heightmap`:

```powershell
$env:TERRAIN_MODE = "heightmap"
$env:TERRAIN_SEED = "2026"
cargo run --release
```

No modo `heightmap`, o campo de altura do menu define a elevação máxima em blocos. Use valores maiores que 1 para visualizar variação. A combinação de escalas preserva formas amplas enquanto adiciona variações menores sem criar emendas entre chunks. Para voltar ao plano:

```powershell
Remove-Item Env:TERRAIN_MODE -ErrorAction SilentlyContinue
cargo run --release
```

O algoritmo de malha padrão é o face culling tradicional. Para testar Greedy Meshing na janela:

```powershell
$env:MESH_MODE = "greedy"
cargo run --release
```

Para voltar ao algoritmo de referência:

```powershell
Remove-Item Env:MESH_MODE -ErrorAction SilentlyContinue
cargo run --release
```

Para testar Binary Greedy Meshing:

```powershell
$env:MESH_MODE = "binary_greedy"
cargo run --release
```

O Binary Greedy Meshing usa máscaras de ocupação e visibilidade em palavras de 64 bits. As operações bitwise identificam faces expostas e formam retângulos; o resultado continua sendo convertido para o formato convencional de vértices e índices usado pelo renderer atual. O algoritmo suporta diretamente chunks de até 64 blocos por eixo. Chunks maiores usam Greedy Meshing convencional como fallback. O algoritmo atual considera todos os blocos sólidos equivalentes, assim como os outros meshers.

Para testar a variante Streaming Binary Greedy Meshing (SBGM):

```powershell
$env:MESH_MODE = "sbgm"
cargo run --release
```

O SBGM percorre o chunk em fatias Z, mantendo duas fatias consecutivas de máscaras de visibilidade. Como o armazenamento dos blocos percorre X de forma contígua, a construção de cada fatia lê os blocos em ordem sequencial. As faces normais a Z são mescladas dentro da fatia atual; faces normais a X e Y mantêm comprimentos de execução por célula e são emitidas quando a próxima fatia encerra a execução. O estado temporário é proporcional a S², sem criar seis máscaras do volume inteiro. Chunks de até 64 blocos por eixo são suportados; acima desse limite, o algoritmo usa Greedy convencional como fallback.

Esta é uma implementação Rust adaptada à estrutura de armazenamento e ao formato de malha do protótipo, inspirada no projeto experimental [Streaming Binary Greedy Meshing](https://github.com/dmadevice/streaming-binary-greedy-meshing). Ela não é uma cópia direta da implementação C++ SIMD desse projeto. Os quatro algoritmos ainda consideram todos os blocos sólidos equivalentes e produzem vértices/índices convencionais.

## Benchmark de CPU

O benchmark original roda sem abrir janela ou inicializar a GPU. Ele compara Face Culling, Greedy Meshing, Binary Greedy Meshing e SBGM com chunks de 8, 16 e 32 blocos por eixo. **Todos os tamanhos usam exatamente a mesma região física**; por padrão, ela mede 128 × 128 × 64 blocos (1.048.576 voxels). Se `BENCHMARK_TERRAIN_HEIGHT` for alterado, somente a altura comum muda. Assim, um tamanho de chunk não recebe vantagem por processar menos terreno.

```powershell
cargo run --release -- --benchmark
```

Por padrão, são feitas três repetições e o resultado usa a mediana. Para definir a quantidade explicitamente, use `--repeats N` (essa opção tem prioridade sobre a variável de ambiente):

```powershell
cargo run --release -- --benchmark --repeats 20
```

Também é possível configurar pela variável `BENCHMARK_REPEATS`:

```powershell
$env:BENCHMARK_REPEATS = "20"
cargo run --release -- --benchmark
```

O programa informa no terminal quantas repetições selecionou. Valores entre 1 e 1000 são aceitos; valores inválidos ou fora desse intervalo geram uma mensagem de erro em vez de serem silenciosamente substituídos por 3 ou limitados.

A quantidade de repetições também é registrada na coluna `repeats` do CSV. Os resultados são exibidos no terminal e salvos automaticamente em `benchmark_results.csv`, no diretório em que o comando foi executado (normalmente a pasta raiz do projeto). O arquivo é recriado a cada execução.

### Benchmark de atualização de chunks

Os dois testes seguintes medem o tempo de reconstrução das malhas CPU depois de uma alteração de bloco. A alteração e a restauração do bloco acontecem fora do intervalo cronometrado; a medição cobre somente a reconstrução das malhas afetadas.

**1. Atualização parcial — somente o chunk alterado:**

```powershell
cargo run --release -- --benchmark-partial-update
```

O teste remove temporariamente um bloco no interior de um chunk e reconstrói somente a malha desse chunk. O resultado é salvo em `benchmark_partial_update.csv`.

**2. Atualização de fronteira — chunk alterado e vizinhos:**

```powershell
cargo run --release -- --benchmark-boundary-update
```

O bloco é removido junto à face positiva de X. O teste reconstrói a malha do chunk alterado e a dos seis vizinhos ortogonais carregados, reproduzindo a política de invalidação usada atualmente pelo streaming. A configuração do teste mantém os seis vizinhos disponíveis. O resultado é salvo em `benchmark_boundary_update.csv`.

Ambos os testes executam Face Culling, Greedy Meshing, Binary Greedy Meshing e SBGM e registram a quantidade de repetições, de chunks reconstruídos, tempo mediano, vértices, triângulos e memória estimada da geometria.

**3. Atualizações frequentes em vários chunks:**

```powershell
cargo run --release -- --benchmark-multi-chunk-update --repeats 20
```

O teste aplica um lote de 16 alterações de blocos, distribuídas por 16 chunks distintos da região carregada. Em seguida, reconstrói as 16 malhas afetadas. O processo é repetido para chunks de 8, 16 e 32 blocos por eixo e para os quatro algoritmos. A geração do mundo, as alterações e a restauração dos blocos ficam fora do intervalo cronometrado; a medição cobre a reconstrução das 16 malhas. O resultado é salvo em `benchmark_multi_chunk_update.csv`.

Esse cenário representa uma sequência de edições que atinge vários chunks antes da reconstrução, permitindo comparar o custo de atualizar uma região dispersa em vez de reconstruir apenas um chunk isolado. As edições são feitas no interior dos chunks, portanto o teste não inclui a invalidação de chunks vizinhos por mudanças em fronteiras.

### Benchmark de construção paralela

Para comparar a construção das malhas com diferentes quantidades de threads:

```powershell
cargo run --release -- --benchmark-parallel
```

O teste usa a mesma região física de 128 × 128 × 64 blocos, dividida em 8 × 8 × 4 chunks quando o tamanho é 16. Compara Face Culling, Greedy Meshing, Binary Greedy Meshing e SBGM e testa 1, 2, 4 e 8 threads. A execução com uma thread é a referência sequencial. O CSV registra a quantidade de repetições. O CSV separa o tempo total (inclui criação e junção das threads) do tempo da fase de malhagem (medido depois que todos os workers foram criados e sincronizados). Também registra aceleração (`speedup`) e eficiência paralela da fase de malhagem, além da aceleração ponta a ponta. A geração do mundo e a ordenação/preparação da lista de chunks ficam fora das medições. O resultado é salvo em `benchmark_parallel_results.csv`.

### Benchmark de geração e reconstrução paralelas

Para medir separadamente a geração dos dados dos chunks e a reconstrução das malhas com múltiplas threads:

```powershell
cargo run --release -- --benchmark-parallel-world --repeats 20
```

O teste compara 1, 2, 4 e 8 threads para chunks de 8, 16 e 32 blocos por eixo, sempre na mesma região física de 128 × 128 × 64 blocos e com o mesmo terreno/seed. A etapa de geração cria os chunks em workers e depois os insere no mundo; a etapa de reconstrução constrói as malhas dos chunks já carregados. Ambas registram tempo ponta a ponta e tempo da fase medida, aceleração e eficiência. A reconstrução é comparada nos quatro algoritmos. O resultado é salvo em `benchmark_parallel_world.csv`.

Esse teste não substitui `--benchmark-parallel`: o benchmark anterior mede somente a reconstrução paralela de malhas em chunk 16. Este novo mede geração paralela e reconstrução para os três tamanhos. O benchmark de atualizações frequentes em vários chunks já existe em `--benchmark-multi-chunk-update`; ele altera 16 chunks distintos por lote e reconstrói suas 16 malhas.

### Benchmark de diferentes formatos de terreno

Para comparar os algoritmos em geometrias que expõem padrões diferentes de faces:

```powershell
cargo run --release -- --benchmark-terrain-profiles --repeats 20
```

O teste gera sete perfis determinísticos: superfície plana, colinas, cristas íngremes, terreno em terraços, cavernas, blocos aleatórios e padrão xadrez 3D. Todos usam o mesmo volume físico de 128 × 128 × altura e são comparados com chunks 8, 16 e 32 e os quatro algoritmos. O CSV `benchmark_terrain_profiles.csv` registra blocos sólidos, geometria e tempo mediano de malhagem. Esses perfis são cenários sintéticos de benchmark, não novos modos selecionáveis no jogo.

### Benchmark de construção e destruição

```powershell
cargo run --release -- --benchmark-build-destroy --repeats 20
```

O teste constrói e destrói paredes em dois cenários: uma parede contida em um chunk e outra que atravessa uma fronteira entre chunks. Para cada algoritmo, registra separadamente o tempo de alteração dos blocos e o tempo de reconstrução das malhas após construir e após destruir. Compara chunks 8, 16 e 32 na mesma região física. O resultado é salvo em `benchmark_build_destroy.csv`.

### Benchmark de streaming

```powershell
cargo run --release -- --benchmark-streaming
```

O teste usa o `ChunkWorkerPool` real do protótipo e compara 1, 2, 4 e 8 workers. Cada configuração percorre 17 posições: começa com o carregamento da região e depois desloca a janela em saltos de quatro chunks, primeiro em X e depois em Z. Cada deslocamento substitui metade da região horizontal desejada, gerando pressão sobre a fila enquanto workers ainda podem estar processando solicitações antigas. A cada passo, o benchmark concede apenas 12 ms para carregamento antes de avançar, cancela jobs antigos ainda enfileirados, mantém chunks que continuam na região, e descarta resultados de gerações obsoletas. O CSV `benchmark_streaming.csv` registra solicitações aceitas/rejeitadas, cancelamentos, profundidade da fila, workers ativos, resultados concluídos/obsoletos, pendências e tempos por passo. No fim, mede separadamente a drenagem da região final e o tempo até todos os workers ficarem ociosos. Depois, envia um burst de solicitações maior que a capacidade da fila de geração para medir rejeições e confirmar que o backlog permanece limitado; os resultados desse burst são drenados sem inserir os chunks no mundo. Cada configuração de workers executa um percurso e um burst determinísticos; `--repeats` não replica esses cenários. O cache é isolado em uma pasta temporária e removido ao final.

### Benchmark de renderização

```powershell
cargo run --release -- --benchmark-rendering --repeats 20
```

O teste utiliza o mesmo `Renderer`, shader e pipeline de terreno do protótipo, mas desenha em uma textura offscreen, sem criar janela ou apresentar a imagem na tela. Compara regiões visíveis de raios 1, 2 e 4 e os quatro algoritmos. O CSV `benchmark_rendering.csv` separa construção CPU, upload GPU e tempo ponta a ponta de cada quadro offscreen; também apresenta FPS equivalente calculado a partir desse tempo. Esse valor não é FPS real do jogo: não inclui apresentação da janela, VSync, HUD nem o restante do trabalho por quadro.

### Teste prolongado de estabilidade

```powershell
cargo run --release -- --benchmark-stability
```

O teste repete a geração de regiões móveis, alteração e restauração de blocos e reconstrução de malhas até completar 30 segundos. Também verifica invariantes de chunks/blocos e registra ciclos, edições, reconstruções e memória residente observada do processo. Para alterar a duração no PowerShell:

```powershell
$env:BENCHMARK_STABILITY_SECONDS = "120"
cargo run --release -- --benchmark-stability
```

O intervalo aceito é de 1 a 3600 segundos. O resultado é salvo em `benchmark_stability.csv`. Esse teste é um stress test automatizado de CPU/memória; não substitui uma sessão prolongada com janela aberta e apresentação gráfica.

### Benchmark de memória RAM

Para medir a memória residente do processo durante a construção das malhas:

```powershell
cargo run --release -- --benchmark-memory --repeats 20
```

O benchmark compara chunks de 8, 16 e 32 blocos por eixo usando a mesma região física, que por padrão mede 128 × 128 × 64 blocos. Isso resulta, respectivamente, em 2.048, 256 e 32 chunks. Cada algoritmo é executado em um processo filho separado. Isso evita que páginas de heap mantidas pelo alocador de um algoritmo contaminem a medição do seguinte. O mundo é gerado antes da leitura-base; depois, as malhas de todos os chunks são construídas e mantidas simultaneamente até o fim de cada passagem. O monitor consulta a memória residente do processo em intervalos nominais de 1 ms. O parâmetro `--repeats` define quantas passagens completas são realizadas para aumentar a chance de observar o pico.

O arquivo `benchmark_memory.csv` registra:

- `world_block_storage_bytes`: bytes ocupados somente pelos arrays de blocos do mundo, sem metadados do `HashMap` ou do alocador.
- `mesh_output_bytes`: tamanho efetivo dos vértices e índices das malhas construídas.
- `mesh_output_capacity_bytes`: capacidade reservada pelos vetores de vértices e índices, incluindo a capacidade da lista de malhas.
- `process_ram_before_bytes`: memória residente após a geração do mundo e antes da construção das malhas.
- `process_ram_peak_bytes`: maior leitura residente observada durante as passagens.
- `process_ram_after_drop_bytes`: memória residente observada depois de liberar as malhas.
- `peak_additional_ram_bytes`: diferença entre o pico observado e a leitura-base.
- `ram_after_drop_delta_bytes`: quanto a memória residente final ficou acima da leitura-base após liberar as malhas.

A leitura do processo inclui o runtime, o mundo e as alocações auxiliares; não é um contador isolado das alocações internas do algoritmo. A amostragem pode não capturar picos extremamente breves. A memória residente também pode continuar alta depois de liberar as malhas porque o alocador pode conservar páginas para reutilização; isso, isoladamente, não indica vazamento. As leituras representam a memória residente informada pelo sistema operacional para o processo. O pico é o maior valor observado pelo monitor e pode ficar abaixo de um pico muito breve; não é uma leitura de VRAM.

### Benchmark de atualização com GPU

Para medir também a etapa gráfica da atualização, incluindo alocação dos buffers e transferência dos dados para a GPU:

```powershell
cargo run --release -- --benchmark-gpu --repeats 20
```

Esse benchmark não abre janela: cria uma instância wgpu sem superfície, seleciona um adaptador e cria um dispositivo gráfico. Para os cenários de atualização parcial e de fronteira, ele compara Face Culling, Greedy Meshing, Binary Greedy Meshing e SBGM e registra separadamente:

- Tempo de construção da malha na CPU.
- Tempo de criação dos buffers de vértices e índices na GPU.
- Tempo de envio dos dados, submissão da fila e espera até a conclusão da transferência.
- Tempo total da atualização, desde o início da construção da malha até a conclusão do upload.
- Quantidade de vértices/triângulos e bytes de geometria mantidos nos buffers GPU.

O teste executa uma rodada de aquecimento por algoritmo/cenário, descartada das estatísticas, e depois usa a mediana das repetições definidas por `BENCHMARK_REPEATS`. Os resultados são salvos em `benchmark_gpu_update_results.csv`, incluindo o nome, backend e tipo do adaptador.

**Memória GPU:** `gpu_buffer_bytes` representa a soma dos tamanhos solicitados para os buffers de vértices e índices criados pelo benchmark. É uma estimativa da memória de geometria gerenciada pelo protótipo, não uma leitura do consumo total de VRAM feito pelo driver. O tempo de transferência é medido de forma ponta a ponta com wgpu; não é um contador isolado do tempo interno do hardware.

Esse teste requer um adaptador gráfico disponível e não mede rasterização, desenho na tela ou FPS. No Windows, DX12 é o backend padrão, assim como na janela do protótipo. A variável `WGPU_BACKEND` pode selecionar outro backend para diagnóstico.

### Executar todos os benchmarks

```powershell
cargo run --release -- --benchmark-all --repeats 20
```

Para comparar os mesmos benchmarks em terreno procedural (em vez do terreno plano padrão), configure o modo, a seed e a altura máxima antes de executar:

```powershell
$env:TERRAIN_MODE = "procedural"
$env:TERRAIN_SEED = "2026"
$env:BENCHMARK_TERRAIN_HEIGHT = "64"
cargo run --release -- --benchmark-all --repeats 20
```

O valor `heightmap` também pode ser usado em `TERRAIN_MODE`. O padrão de altura procedural do benchmark é 64 blocos quando `BENCHMARK_TERRAIN_HEIGHT` não é informado. Para comparar chunks de 8, 16 e 32 blocos sem alterar o volume físico, a altura configurada precisa ser múltipla de 32; a largura e a profundidade permanecem em 128 blocos. O valor também precisa ser de pelo menos 64 blocos para os testes de atualização com chunk 16 manterem três camadas verticais disponíveis e preservar a comparação com altura divisível por 32. Os CSVs registram dimensões do mundo e quantidade de chunks em cada linha, além de `terrain_mode` e `terrain_seed`. A configuração de terreno é aplicada uniformemente nos testes de malhagem completa, atualizações, perfis geométricos, construção/destruição, streaming, paralelismo, estabilidade, RAM e GPU.

O relatório `benchmark_report.json` inclui um objeto `terrain` com modo, seed e altura máxima, além de um objeto `world` com dimensões físicas, volume em voxels e a confirmação de que os limites são iguais nas comparações de tamanho de chunk.

Esse comando executa os benchmarks de geração e malhagem completa, atualizações, construção/destruição, perfis de terreno, construção paralela, streaming, estabilidade, memória RAM, upload GPU e renderização offscreen. Os treze resultados são gravados em CSV na pasta raiz. Os dois testes gráficos precisam de um adaptador wgpu funcional; o benchmark de renderização desenha em textura offscreen e não mede apresentação da janela.

### Executar toda a validação com um comando

Na pasta raiz do projeto, execute:

```powershell
powershell -ExecutionPolicy Bypass -File .\test-all.ps1 -Repeats 20
```

O script `test-all.ps1` executa, em sequência:

1. Formatação automática e verificação com rustfmt.
2. Testes automatizados com `cargo test --all-targets`.
3. Verificação de compilação com `cargo check --all-targets`.
4. Build Release para Windows.
5. Todos os treze conjuntos de benchmarks, incluindo perfis de terreno, construção/destruição, streaming, estabilidade, paralelismo, RAM, upload GPU e renderização offscreen.
6. Consolidação dos resultados e validação de um único relatório JSON.

O resultado final é `benchmark_report.json`. Ele possui seções independentes para `full_meshing`, `partial_update`, `boundary_update`, `multi_chunk_update`, `parallel_meshing`, `parallel_world_generation_and_remeshing`, `terrain_profiles`, `build_destroy`, `streaming`, `stability`, `rendering`, `ram_usage` e `gpu_update`. Cada seção preserva as colunas do benchmark original, com números armazenados como números JSON (não como texto). O arquivo também inclui versão do formato, horário UTC, repetições, algoritmos, informações do hardware disponíveis e estado das etapas de validação. Assim, os dados de benchmarks diferentes não são misturados em uma tabela com colunas incompatíveis.

Os treze CSVs são usados apenas como arquivos intermediários: depois que o JSON é criado e reaberto com sucesso, o script os remove. Se uma etapa falhar antes da consolidação, os CSVs já produzidos são mantidos para diagnóstico. O script para na primeira etapa que retornar erro. O parâmetro `-Repeats` controla as repetições dos benchmarks e aceita valores de 1 a 1000 (padrão: 20). A formatação automática pode alterar arquivos Rust localmente. O teste GPU exige um adaptador gráfico compatível.

Os comandos de benchmark executados individualmente continuam produzindo seus CSVs próprios. O relatório único é gerado pelo script `test-all.ps1`.

**Limitações das medições:** o benchmark GPU de atualização mede construção da malha, criação e transferência de buffers; não mede rasterização. O teste de renderização mede a conclusão de quadros offscreen e calcula um FPS equivalente, mas não mede FPS real de janela, VSync ou HUD. O teste de estabilidade não substitui uma execução manual prolongada com a janela aberta. Para comparações confiáveis, execute em Release, feche aplicações pesadas e mantenha as mesmas condições de hardware.

## Persistência do mundo

O protótipo salva os dados dos chunks em arquivos binários versionados. O padrão é criar a pasta `world_chunks` ao lado do executável; para escolher outro local, defina `WORLD_SAVE_DIR` antes de iniciar:

```powershell
$env:WORLD_SAVE_DIR = "D:\Jogos\Teste_craicao\saves"
cargo run --release
```

O protótipo salva chunks ao descarregá-los, restaura arquivos existentes antes de gerar novamente e registra a configuração do mundo, o modo/seed do terreno e a posição central da região ativa. Ao abrir novamente, o mesmo mundo e a mesma região são restaurados. A persistência ainda não representa alterações feitas durante o gameplay.

Para iniciar um mundo limpo, feche o programa e apague a pasta definida em `WORLD_SAVE_DIR` (ou a pasta `world_chunks` padrão). A configuração persistida prevalece sobre `CHUNK_RADIUS`, `TERRAIN_MODE` e `TERRAIN_SEED`; remova os arquivos salvos para que as variáveis de ambiente voltem a definir o mundo inicial.

## Streaming de chunks

A câmera mantém a região quadrada definida pelo raio ao seu redor. Chunks novos são carregados por workers e os que ficam fora da região são descarregados e salvos. A malha do chunk e de seus seis vizinhos é atualizada quando uma fronteira muda.

## O que aparece na janela

A configuração inicial gera 81 chunks (9 × 9), com 16 × 16 × 16 posições cada. O terreno inicial tem uma camada sólida. As bordas dos chunks são mostradas inicialmente como uma grade 3D amarela, inclusive nas divisões de camadas verticais quando a altura do terreno exige mais de um chunk em Y; essa visualização pode ser desativada no menu de pausa.

### Controles da câmera de inspeção

| Controle | Ação |
|---|---|
| W / A / S / D ou setas | Deslocar a área observada |
| Q / E | Girar a câmera |
| Scroll do mouse | Aproximar ou afastar |
| Shift | Aumentar a velocidade de deslocamento |
| Esc | Abrir/fechar o menu de configuração e pausar/retomar |

Um disco azul-escuro marca o centro observado e representa o jogador neste teste; por enquanto, os controles movem a câmera de inspeção e o marcador acompanha seu centro. Ainda não há movimento independente do personagem.

## Arquitetura

- `src/world`: coordenadas, blocos, chunks, gerenciador do mundo e geração.
- `src/mesh`: Face Culling, Greedy Meshing, Binary Greedy Meshing, SBGM e definição dos vértices.
- `src/renderer`: câmera, pipelines wgpu e buffers por chunk.
- `src/app`: inicialização, janela, entrada e ciclo principal.
- `src/benchmark.rs`: benchmark reproduzível das etapas de CPU.
- `src/benchmark/updates.rs`: benchmarks de atualização parcial e de fronteira.\n- `src/benchmark/multi_update.rs`: benchmark de atualizações em lote distribuídas por vários chunks.
- `src/benchmark/parallel.rs`: comparação da construção sequencial e paralela das malhas (chunk 16).\n- `src/benchmark/parallel_world.rs`: geração de chunks e reconstrução de malhas em paralelo (chunks 8, 16 e 32).
- `src/debug`: métricas apresentadas na janela.
- `src/shaders`: shaders WGSL do terreno e da interface.

Cada chunk armazena seus blocos em memória contígua. A geometria é construída individualmente por chunk e consulta os vizinhos globais para ocultar faces internas, inclusive nas fronteiras entre chunks. O Greedy Meshing une retângulos coplanares dentro de cada chunk; ele não une geometria entre chunks diferentes.

## Limitações atuais

A câmera mantém uma região quadrada de chunks carregada ao seu redor. Chunks novos são carregados/gerados por um pool fixo de workers, enquanto chunks fora do raio são descarregados e salvos em disco. A chegada ou saída de um chunk atualiza somente ele e seus vizinhos imediatos para corrigir faces de fronteira. A API lógica `World::set_block` permite alterar blocos programaticamente e é usada pelos benchmarks, mas a janela ainda não possui edição/interação de blocos. Ainda não há LOD ou origem flutuante. As métricas de memória são estimativas dos dados de blocos e dos buffers de geometria; não representam o consumo total do processo nem o uso total da GPU.

O GitHub Actions valida formatação, testes, compilação e build Release para Windows x64.


## Benchmark de multidões e colisões com paredes

Execute `cargo run --release -- --benchmark-zombie-crowd --repeats 5` para comparar repulsão suave, PBD com 1, 4 e 8 iterações, pressão local inspirada em SPH e combinação híbrida pressão + PBD (três iterações). Os cenários são concentração densa e passagem com parede física de blocos `Wall`, com abertura central. O CSV `benchmark_zombie_crowd.csv` registra tempo mediano/p95 por quadro, custo da grade separado do solver, pares candidatos, sobreposições residuais, vizinhos de pressão, eventos de contato com paredes, iterações e memória estimada. O teste mede colisão por 12 quadros em cada repetição; não mede pathfinding que contorne paredes.

A atualização integrada mantém a repulsão suave como referência até que os resultados justifiquem trocar o solver padrão. PBD aplica correções posicionais simétricas; a pressão local aplica separação gradual dentro de um raio de suporte de três diâmetros. Blocos `Wall` recebem projeção círculo-retângulo no plano XZ. Blocos `Ground` continuam definindo a altura e não bloqueiam o deslocamento horizontal.
