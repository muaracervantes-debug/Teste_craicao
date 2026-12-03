# Arquitetura atual do protótipo

Este documento descreve a arquitetura do protótipo técnico de mundo 3D em chunks. O escopo inclui zumbis como agentes de teste de navegação e um marcador visual para o jogador no centro da câmera. Ainda não há controle independente do personagem, combate ou estruturas de gameplay; a geração pode ser plana ou usar um heightmap determinístico.

## Responsabilidades

- `world`: mantém os dados lógicos dos blocos e o registro dos chunks carregados; gera chunks individualmente e fornece um pool de workers para a geração CPU assíncrona.
- `mesh`: converte os dados de um chunk em vértices e índices, com Face Culling, Greedy Meshing, Binary Greedy Meshing e Streaming Binary Greedy Meshing (SBGM).
- `benchmark`: mede geração, construção completa de malhas, reconstrução incremental, construção paralela e memória residente do processo; o benchmark GPU mede criação/transferência dos buffers em um dispositivo wgpu sem superfície.
- `renderer`: mantém os recursos da GPU, renderiza uma malha por chunk, desenha a grade de bordas e renderiza zumbis por instancing em um buffer de instâncias compartilhado.
- `app`: inicializa janela, superfície gráfica, entrada, ciclo principal e atualização da simulação de zumbis.
- `zombies`: mantém os agentes em um vetor compacto e calcula um Flow Field compartilhado por Dijkstra em uma grade horizontal; cada agente apenas consulta a direção local.
- `debug`: expõe métricas simples durante os testes.

Os dados do mundo não armazenam buffers da GPU. A camada de renderização recebe uma malha pronta e cria os buffers necessários.

## Coordenadas

O mundo usa uma grade tridimensional inteira:

- X e Z: eixos horizontais.
- Y: eixo vertical.
- O tamanho de cada chunk é configurável entre 4 e 64 blocos por eixo; o padrão é 16 × 16 × 16.
- Para um chunk de lado `S`, o índice linear é `x + S * (z + S * y)`.

A conversão de coordenadas globais utiliza divisão e resto euclidianos. Assim, posições negativas também resultam em coordenadas locais no intervalo `0..S-1`.

## Dados de um chunk

Cada chunk armazena `S³` identificadores de bloco em um vetor contíguo (4.096 bytes no tamanho padrão 16³). O identificador `Air` representa espaço vazio e `Ground` representa o bloco sólido usado pelo terreno inicial.

A estrutura não cria objetos independentes por bloco.

## Gerenciamento do mundo

O mundo utiliza um `HashMap<ChunkCoord, Chunk>` para localizar chunks pelas coordenadas inteiras. A estrutura não assume que o mundo completo terá dimensões fixas. A região ativa é centrada no chunk horizontal observado pela câmera; ao cruzar uma fronteira, chunks fora do raio são descarregados e novos são solicitados aos workers. O raio define a região quadrada de chunks que permanece carregada.

A região inicial padrão possui 9 × 9 chunks, de coordenadas -4 a 4 nos eixos X e Z; a configuração permite alterar esse raio. O modo padrão preenche uma camada plana. O modo opcional `TERRAIN_MODE=heightmap` (ou `procedural`) combina ruído de valor fractal (fBm) em três camadas: formas amplas (escala inicial de 192 blocos, 4 oitavas), colinas (48 blocos, 4 oitavas) e detalhes locais (16 blocos, 3 oitavas). Cada oitava reduz a escala e a amplitude pela metade. As camadas recebem pesos de 45%, 40% e 15%, respectivamente, e passam por um ajuste contínuo de contraste antes da conversão para altura inteira. `TERRAIN_SEED` determina o campo; `layer_height` define a altura máxima das colunas. Cada amostra usa coordenadas globais e interpolação suave, portanto chunks gerados separadamente mantêm a mesma superfície nas fronteiras.

A API `World::set_block(BlockPos, BlockId)` altera um bloco somente quando o chunk correspondente está carregado. Ela é usada pelos benchmarks de atualização e fornece a operação lógica básica para um futuro sistema de edição; a janela ainda não chama essa função.

## Construção da malha

A malha é construída por chunk. Para cada bloco sólido, o mesher testa seus seis vizinhos e cria apenas as faces sem um bloco sólido adjacente.

A consulta de vizinhos passa pelo gerenciador do mundo, portanto também funciona nas bordas entre chunks. Isso evita que faces internas sejam geradas somente porque a fronteira entre chunks foi atravessada.

A implementação disponibiliza quatro algoritmos. O Face Culling de referência emite uma quad para cada face exposta. O Greedy Meshing percorre máscaras 2D booleanas por orientação e camada, unindo células adjacentes em retângulos coplanares. O Binary Greedy Meshing empacota a ocupação e as faces visíveis em linhas de 64 bits; operações bitwise calculam a visibilidade entre planos e identificam trechos contíguos para a união em retângulos. O Streaming Binary Greedy Meshing (SBGM) adapta a ideia de streaming por fatias ao armazenamento X-contíguo do projeto: percorre o chunk em Z, mantém duas fatias consecutivas de máscaras e estado O(S²) para comprimentos de execução, emitindo faces X/Y quando a próxima fatia encerra uma execução e mesclando faces Z na fatia atual. Isso evita construir seis máscaras de faces para o volume inteiro e melhora a localidade das leituras do armazenamento de blocos.

Nos algoritmos greedy, a união acontece somente dentro do chunk atual e as faces de fronteira consultam os chunks vizinhos. Binary Greedy e SBGM operam diretamente em chunks de até 64 blocos por eixo; acima desse limite usam Greedy convencional como fallback. Os quatro algoritmos continuam produzindo o formato convencional de vértices e índices do renderer. Os modos são selecionados por `MESH_MODE=greedy`, `MESH_MODE=binary_greedy` ou `MESH_MODE=sbgm`; sem essa variável, o protótipo mantém Face Culling como padrão até que os benchmarks no hardware de destino justifiquem a troca.

A implementação SBGM é uma adaptação em Rust, não uma tradução direta da versão C++ SIMD. O conceito foi inspirado no projeto experimental [dmadevice/streaming-binary-greedy-meshing](https://github.com/dmadevice/streaming-binary-greedy-meshing).

## Geração assíncrona e streaming

A função `generate_chunk` cria somente os dados CPU de um chunk e não consulta chunks vizinhos. `ChunkWorkerPool` executa essas tarefas em um número fixo de threads, usando uma fila protegida por mutex/condvar e um canal de resultados. Cada solicitação carrega uma geração (epoch); resultados de gerações antigas são descartados após mudanças de região/configuração. Ao mover a câmera, a fila ainda não iniciada é cancelada e as novas solicitações são reordenadas por distância ao centro somente uma vez por região, evitando ordenar a lista a cada quadro. A thread principal aceita no máximo oito resultados por quadro, insere os dados no mundo e executa malhagem/upload na GPU.

Quando um chunk entra ou sai, somente ele e seus seis vizinhos ortogonais são remalhados, para recalcular as faces que dependem da fronteira. Os chunks fora da região ativa são removidos dos dados CPU e dos buffers GPU.

## Simulação de zumbis e Flow Field

A simulação mantém os zumbis em um vetor contíguo de estruturas pequenas. Todos compartilham um único campo de navegação 2D, calculado a partir do centro da câmera. O campo usa células de 4 × 4 blocos e Dijkstra com oito vizinhos; a diferença de altura entre células adiciona custo ao deslocamento, favorecendo trajetos menos íngremes. O campo é atualizado em intervalos de 250 ms ou quando o alvo muda de célula. Cada zumbi consulta a direção pré-calculada e se move a velocidade própria, sem executar busca de caminho individual. A separação local usa grade espacial configurável, pressão local inspirada em SPH e correções PBD. A atualização integrada usa o solver híbrido com três iterações. O benchmark compara PBD com 1, 4 e 8 iterações, pressão e os demais modos. Blocos Wall recebem projeção círculo–AABB no plano XZ; o Flow Field ainda não os considera para escolher rotas alternativas. O tamanho padrão da célula espacial continua em 4 blocos até que os benchmarks indiquem uma alternativa melhor.

A representação visual continua sendo um disco verde horizontal, mas sua geometria não é mais construída na CPU. Cada entidade gera um registro de instância de 28 bytes (centro, raio e cor); o vertex shader usa `vertex_index` para produzir os seis vértices de um quad compartilhado, e o fragment shader descarta os pixels fora do círculo. O renderer envia os registros em um único buffer de instâncias e executa uma chamada instanciada para a população. O marcador do jogador é outro registro no mesmo lote, com raio e cor azul-escura. Essa etapa ainda não utiliza Sprite Atlas ou texturas; preserva os discos sólidos para isolar o ganho do instancing.

## Colisão suave entre zumbis

A simulação trata cada zumbi como um círculo no plano XZ, com raio de 0,42 bloco. Depois do movimento, a grade espacial encontra pares que podem se sobrepor. Cada par é processado uma única vez; o raio de busca em células é calculado a partir do diâmetro do zumbi e do tamanho da célula, garantindo cobertura também quando a célula é menor que o diâmetro. A distância circular exata confirma se existe sobreposição. A correção é simétrica e parcial: cada zumbi recebe metade de uma pequena separação, acumulada em um vetor temporário reutilizável. A resposta é escalada pelo delta time para reduzir diferenças entre taxas de quadros, e o deslocamento corretivo total é limitado a 7,2 blocos por segundo (0,12 por quadro a 60 Hz) para evitar saltos em aglomerações densas. Quando dois centros coincidem, uma direção cardinal determinística evita divisão por zero. A grade é reconstruída antes da resolução e novamente depois, mantendo consultas futuras coerentes com as posições corrigidas. A colisão ainda não considera o marcador azul do jogador nem empurrões de estruturas. Blocos Wall são tratados no estágio local de projeção física, mas não alteram o custo de navegação do Flow Field.

## Persistência

O `ChunkStore` grava um arquivo versionado para cada coordenada global, armazenando tamanho, coordenadas, comprimento do payload e checksum antes dos bytes compactos dos blocos. O carregamento valida a versão, os metadados, o tamanho, o checksum e os identificadores de bloco; um arquivo inválido é rejeitado e o chunk é regenerado. Os dados ficam separados por tamanho do chunk, altura máxima, modo de terreno e seed para evitar misturar mundos incompatíveis.

A configuração persistida registra tamanho, altura, raio, modo/seed do terreno e centro da região ativa. O diretório padrão é `world_chunks` ao lado do executável; `WORLD_SAVE_DIR` permite escolher outro local. A fila de workers também recebe tarefas de escrita, e leituras do mesmo chunk aguardam a finalização de uma gravação pendente.

## Renderização

Cada chunk com geometria recebe um vertex buffer e um index buffer na GPU. Todos os chunks reutilizam o mesmo pipeline, shader, layout de vértice e uniforme de câmera.

As bordas dos chunks são geradas separadamente como uma grade 3D de linhas, consolidada em um único vertex buffer e enviada em uma única chamada de desenho. A grade acompanha as dimensões configuradas do mundo, incluindo as divisões entre camadas verticais. O pipeline compartilha o uniforme da câmera, usa teste de profundidade e não grava no buffer de profundidade, portanto as linhas atrás do terreno ficam ocultas.

Quando a configuração do mundo muda, o buffer da grade é reconstruído junto com as malhas. Sua memória é incluída na estimativa dos buffers de geometria da GPU.

A câmera atualiza somente o uniforme de transformação. A movimentação da câmera não reconstrói as malhas nem a grade. O menu de pausa permite ocultar ou exibir a grade sem recriar seu buffer.

## Limitações intencionais desta versão

- Sem edição de blocos pela interface/janela; a alteração programática via `World::set_block` é usada pelos benchmarks.
- Sem personagem controlável independente, combate, colisão com o jogador ou interação com estruturas; o disco azul-escuro é somente um marcador do centro da câmera e os zumbis existem como agentes de teste de navegação.
- Sem LOD ou Occlusion Culling.
- Vértices armazenados em coordenadas de mundo em ponto flutuante; origem flutuante será considerada antes de ampliar o mundo para coordenadas muito distantes.

## Cenários de teste da colisão

O benchmark de zumbis executa os três casos para cada população (100, 1.000 e 10.000): (1) distribuição em grade uniforme por toda a região carregada, medindo somente o estágio de colisão; (2) agentes inicialmente dispostos em um anel e atualizados por 30 quadros em direção ao mesmo alvo central, exercitando movimento compartilhado e colisão; (3) agentes concentrados em uma faixa sintética de 0,6 bloco de largura, medindo colisão a partir da mesma configuração inicial em amostras independentes. O terceiro caso testa densidade e sobreposição na passagem, mas não implementa paredes, confinamento físico ou pathfinding que respeite corredores. O CSV registra cenário e amostras para que os custos sejam comparados sem misturar as três distribuições.

## Benchmark dedicado de zumbis

O comando `cargo run --release -- --benchmark-zombies --repeats N` executa cenários independentes com 100, 1.000 e 10.000 zumbis e grava `benchmark_zombies.csv`. O teste usa o mesmo `ZombieSimulation`, construção de instâncias, buffer dinâmico por instância e pipeline wgpu do protótipo. Mede criação da população (incluindo o Flow Field inicial), reconstruções periódicas do campo, movimento por quadro, montagem CPU dos registros de 28 bytes, capacidade do vetor, upload para GPU, espera da fila e renderização offscreen instanciada. O CSV registra quantidade de instâncias, invocações de vértice do quad, bytes/capacidade das instâncias, medianas, p95 e máximos onde aplicável, memória estimada de entidades/campo, adaptador/backend e uma leitura pontual de RAM. A renderização offscreen não mede janela, VSync, HUD ou apresentação e seu FPS equivalente não representa o FPS real do jogo. Esse benchmark é executado separadamente dos conjuntos de benchmark de chunks.

## Benchmark de geração e malhagem

`cargo run --release -- --benchmark` executa medições de CPU sem inicializar a janela ou a GPU. O programa mede geração de mundo e construção de malhas com os quatro algoritmos para chunks de 8, 16 e 32 blocos por eixo. Todas as configurações cobrem exatamente a mesma região física de 128 × 128 × 64 blocos; somente a quantidade de chunks muda (2.048, 256 e 32, respectivamente). O resultado é CSV e usa a mediana de múltiplas execuções. Os benchmarks respeitam `TERRAIN_MODE`, `TERRAIN_SEED` e `BENCHMARK_TERRAIN_HEIGHT`: o modo padrão continua plano; `heightmap`/`procedural` aplica o mesmo gerador procedural e a mesma seed em malhagem completa, atualizações, paralelismo, RAM e GPU. A altura efetiva é registrada como `layer_height`, e o modo/seed aparecem em colunas próprias nos CSVs. A largura e a profundidade são fixas em 128 blocos. A altura precisa ser divisível por 32 para que chunks de 8, 16 e 32 tenham exatamente a mesma extensão vertical. Os benchmarks de atualização exigem pelo menos três camadas verticais e escolhem deterministicamente um bloco sólido dentro de um chunk interno com seis vizinhos carregados, em vez de presumir que uma coordenada fixa sempre contém terreno. O benchmark não mede upload, rasterização ou FPS.

## Benchmarks de atualização incremental

Os comandos `--benchmark-partial-update` e `--benchmark-boundary-update` usam chunk size 16 dentro da região física comum de 128 × 128 × 64 blocos. A alteração de bloco (Ground para Air) e sua restauração ocorrem fora da região cronometrada. Assim, a duração registrada representa a reconstrução CPU das malhas afetadas, não o custo completo da operação de edição nem o upload para GPU.

- Atualização parcial: remove um bloco no interior do chunk central e mede a reconstrução de somente esse chunk.
- Atualização de fronteira: remove um bloco junto à face positiva de X e mede o chunk central e seus seis vizinhos ortogonais carregados. Essa seleção reproduz a política atual de invalidação; embora a alteração esteja em uma única face, todos os vizinhos carregados são reconstruídos.

Cada cenário executa Face Culling, Greedy Meshing, Binary Greedy Meshing e SBGM, usa a mediana das repetições e gera um CSV separado. O arquivo registra quantos chunks foram reconstruídos e o tamanho resultante da geometria.

## Benchmark de memória RAM

`cargo run --release -- --benchmark-memory` compara a memória residente do processo durante a construção das malhas. Para evitar contaminação pelo alocador, o executor cria um processo filho independente para cada combinação de configuração e algoritmo. O mundo é gerado antes da leitura-base. Em seguida, as malhas de todos os chunks são construídas e mantidas vivas simultaneamente; depois de cada passagem, elas são liberadas. O monitor consulta a memória residente do processo em intervalos nominais de 1 ms.

O CSV `benchmark_memory.csv` registra a memória de armazenamento dos blocos, os bytes efetivos e a capacidade reservada das malhas, a leitura residente antes da malhagem, o pico observado e a leitura depois de liberar as malhas. `peak_additional_ram_bytes` é a diferença entre o pico e a leitura-base; `ram_after_drop_delta_bytes` registra quanto da memória residente continua acima da linha-base depois que as malhas são liberadas. O campo de armazenamento do mundo inclui somente os arrays dos blocos, enquanto a leitura residente inclui o runtime, o mundo, metadados e alocações auxiliares.

Cada algoritmo usa um processo separado para reduzir interferência de páginas mantidas pelo alocador. O benchmark realiza o número de passagens indicado por `--repeats`; repetir aumenta a chance de capturar o pico, mas o valor registrado é o maior uso residente observado no processo, não uma média das passagens. A memória residente corresponde às páginas do processo atualmente mapeadas na RAM física, conforme informado pelo sistema operacional. O pico é o maior valor observado nas amostras e pode não capturar um pico muito breve. A memória residente pode permanecer alta após liberar as malhas porque o alocador pode reutilizar páginas; isso, isoladamente, não comprova vazamento. A leitura é de RAM do processo, não de VRAM.

## Benchmark de atualização CPU + GPU

`cargo run --release -- --benchmark-gpu` cria uma instância wgpu sem janela/superfície, solicita um adaptador e cria um dispositivo e uma fila. No Windows, usa DX12 por padrão, respeitando `WGPU_BACKEND` quando definido. O benchmark não inicializa o renderer da janela e não executa rasterização.

Para cada algoritmo e cenário, o fluxo cronometrado é:

1. Construir na CPU as malhas dos chunks invalidados e guardar seus vértices/índices.
2. Criar buffers de vértices e índices na GPU com os usos `VERTEX | COPY_DST` e `INDEX | COPY_DST`.
3. Enfileirar os dados com `Queue::write_buffer`, submeter a fila e aguardar a conclusão da submissão via `Device::poll`.

O CSV separa o tempo da malhagem, a criação dos buffers, o envio/submissão/espera da transferência e o tempo total. A alteração lógica do bloco ocorre antes do início da medição e a restauração depois que a transferência terminou; portanto o resultado isola o custo de reconstrução de geometria e sua atualização nos buffers, não inclui a escrita lógica do bloco nem o desenho do frame.

Uma execução de aquecimento é descartada por algoritmo/cenário. As medições seguintes usam a mediana de `BENCHMARK_REPEATS` repetições. O arquivo `benchmark_gpu_update_results.csv` também registra o adaptador, backend e tipo de dispositivo para facilitar a comparação entre máquinas.

`gpu_buffer_bytes` é a soma exata dos tamanhos solicitados para os buffers de vértices e índices criados pelo benchmark. Não mede alocações internas, alinhamento, cache ou a memória total de VRAM reportada pelo driver. A duração de envio/submissão/espera é uma medição de ponta a ponta no lado da aplicação até a conclusão da submissão; não representa somente o tempo interno do controlador de memória da GPU.

O benchmark não mede rasterização, apresentação, FPS nem uso total da GPU. Ele compara o custo de gerar malhas e transferir geometria para recursos GPU.

## Benchmark de construção paralela

`cargo run --release -- --benchmark-parallel` compara a construção de todas as malhas CPU da região física comum de 128 × 128 × 64 blocos (8 × 8 × 4 = 256 chunks com chunk size 16), para os quatro algoritmos. São testadas 1, 2, 4 e 8 threads. Uma thread representa a execução sequencial; as outras configurações dividem os chunks entre workers usando `std::thread::scope`.

A lista de chunks é preparada e ordenada antes da medição. O benchmark registra duas durações: `end_to_end`, que inclui criação e junção das threads, e `mesh_phase`, iniciada depois que todos os workers foram criados e sincronizados. A fase de malhagem ainda inclui sincronização e junção, mas exclui a criação dos workers. O CSV calcula aceleração e eficiência paralela a partir de `mesh_phase`, além da aceleração ponta a ponta. A estratégia cria threads por execução e não pressupõe um pool persistente de workers.

`cargo run --release -- --benchmark-all` executa o benchmark original, os dois cenários de atualização, o teste paralelo, a medição de RAM e os cenários de atualização CPU + GPU. A opção `--repeats N` define a quantidade de repetições. O benchmark GPU não mede rasterização ou FPS e retorna erro ao processo se não conseguir inicializar o adaptador ou concluir a transferência.

O script `test-all.ps1`, na raiz do repositório, reúne em uma execução a formatação Rust, os testes automatizados, a verificação de compilação, o build Release e os seis conjuntos de benchmarks. Ele importa os CSVs intermediários em `benchmark_report.json`, agrupando cada benchmark em uma seção nomeada e preservando seu esquema original. Campos numéricos são convertidos para números JSON; metadados registram horário, configuração, dimensões físicas do mundo, volume total de voxels, repetições, hardware disponível e etapas de validação. O script verifica as dimensões em todas as linhas dos CSVs antes de gerar o relatório. O script valida o JSON antes de remover os CSVs intermediários. Em caso de falha antes da consolidação, os CSVs permanecem disponíveis para diagnóstico. Execute no PowerShell com `powershell -ExecutionPolicy Bypass -File .\test-all.ps1 -Repeats 20`.


## Resolução de multidões e obstáculos

A simulação disponibiliza quatro solvers locais: repulsão suave de referência, Position Based Dynamics (PBD), pressão local inspirada em Smoothed Particle Hydrodynamics (SPH) e combinação híbrida. PBD reconstrói a grade a cada iteração, acumula correções simétricas de sobreposição e aplica os deslocamentos em conjunto; as iterações são limitadas entre 1 e 8. A pressão considera vizinhos em até três diâmetros e aplica força quadrática decrescente até o raio de suporte. O solver padrão integrado combina pressão e três iterações PBD.

O identificador compacto `BlockId::Wall` representa obstáculo sólido vertical. A colisão aproxima cada zumbi por um círculo no plano XZ e cada bloco Wall por um AABB unitário, projetando o agente para fora quando há interseção. O teste considera o nível vertical ocupado pelo centro do zumbi. Ground continua definindo a altura do terreno. O Flow Field ainda não incorpora paredes: a projeção impede atravessamento local, mas não escolhe rota alternativa.

O comando `--benchmark-zombie-crowd` compara os solvers em concentração densa e passagem com parede e abertura. Registra mediana e p95 do tempo por quadro, custo da grade separado do solver, pares candidatos, sobreposições residuais, vizinhos de pressão, eventos de contato com paredes e memória estimada. Contatos representam agentes projetados em cada quadro, não blocos únicos.
