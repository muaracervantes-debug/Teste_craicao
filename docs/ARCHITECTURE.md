# Arquitetura atual do protótipo

Este documento descreve a arquitetura do protótipo técnico de mundo 3D em chunks. O escopo ainda não inclui jogador, inimigos ou estruturas de gameplay; a geração pode ser plana ou usar um heightmap determinístico.

## Responsabilidades

- `world`: mantém os dados lógicos dos blocos e o registro dos chunks carregados; gera chunks individualmente e fornece um pool de workers para a geração CPU assíncrona.
- `mesh`: converte os dados de um chunk em vértices e índices, com face culling de referência e Greedy Meshing opcional.
- `benchmark`: mede geração e construção de malhas na CPU em várias configurações.
- `renderer`: mantém os recursos da GPU, renderiza uma malha por chunk e desenha a grade de bordas dos chunks.
- `app`: inicializa janela, superfície gráfica, entrada e ciclo principal.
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

A região inicial padrão possui 9 × 9 chunks, de coordenadas -4 a 4 nos eixos X e Z; a configuração permite alterar esse raio. O modo padrão preenche uma camada plana. O modo opcional `TERRAIN_MODE=heightmap` usa ruído de valor 2D determinístico com `TERRAIN_SEED`; o campo `layer_height` define a altura máxima das colunas. As amostras usam coordenadas globais, evitando descontinuidade nas fronteiras entre chunks.

## Construção da malha

A malha é construída por chunk. Para cada bloco sólido, o mesher testa seus seis vizinhos e cria apenas as faces sem um bloco sólido adjacente.

A consulta de vizinhos passa pelo gerenciador do mundo, portanto também funciona nas bordas entre chunks. Isso evita que faces internas sejam geradas somente porque a fronteira entre chunks foi atravessada.

A implementação disponibiliza dois algoritmos. O face culling de referência emite uma quad para cada face exposta. O Greedy Meshing percorre máscaras 2D por orientação e camada, unindo células adjacentes em retângulos coplanares. A união acontece somente dentro do chunk atual; consultas de vizinhança continuam sendo globais, então faces voltadas para chunks sólidos são descartadas. O modo é selecionado por `MESH_MODE=greedy`; sem essa variável, o protótipo mantém face culling como padrão até que os benchmarks no hardware de destino justifiquem a troca.

## Geração assíncrona e streaming

A função `generate_chunk` cria somente os dados CPU de um chunk e não consulta chunks vizinhos. `ChunkWorkerPool` executa essas tarefas em um número fixo de threads, usando uma fila protegida por mutex/condvar e um canal de resultados. Cada solicitação carrega uma geração (epoch); resultados de gerações antigas são descartados após mudanças de região/configuração. Ao mover a câmera, a fila ainda não iniciada é cancelada e as novas solicitações são reordenadas por distância ao centro somente uma vez por região, evitando ordenar a lista a cada quadro. A thread principal aceita no máximo oito resultados por quadro, insere os dados no mundo e executa malhagem/upload na GPU.

Quando um chunk entra ou sai, somente ele e seus seis vizinhos ortogonais são remalhados, para recalcular as faces que dependem da fronteira. Os chunks fora da região ativa são removidos dos dados CPU e dos buffers GPU.

## Persistência

O `ChunkStore` grava um arquivo versionado para cada coordenada global, armazenando tamanho, coordenadas, comprimento do payload e checksum antes dos bytes compactos dos blocos. O carregamento valida a versão, os metadados, o tamanho, o checksum e os identificadores de bloco; um arquivo inválido é rejeitado e o chunk é regenerado. Os dados ficam separados por tamanho do chunk, altura máxima, modo de terreno e seed para evitar misturar mundos incompatíveis.

A configuração persistida registra tamanho, altura, raio, modo/seed do terreno e centro da região ativa. O diretório padrão é `world_chunks` ao lado do executável; `WORLD_SAVE_DIR` permite escolher outro local. A fila de workers também recebe tarefas de escrita, e leituras do mesmo chunk aguardam a finalização de uma gravação pendente.

## Renderização

Cada chunk com geometria recebe um vertex buffer e um index buffer na GPU. Todos os chunks reutilizam o mesmo pipeline, shader, layout de vértice e uniforme de câmera.

As bordas dos chunks são geradas separadamente como uma grade 3D de linhas, consolidada em um único vertex buffer e enviada em uma única chamada de desenho. A grade acompanha as dimensões configuradas do mundo, incluindo as divisões entre camadas verticais. O pipeline compartilha o uniforme da câmera, usa teste de profundidade e não grava no buffer de profundidade, portanto as linhas atrás do terreno ficam ocultas.

Quando a configuração do mundo muda, o buffer da grade é reconstruído junto com as malhas. Sua memória é incluída na estimativa dos buffers de geometria da GPU.

A câmera atualiza somente o uniforme de transformação. A movimentação da câmera não reconstrói as malhas nem a grade.

## Limitações intencionais desta versão

- Sem edição de blocos.
- Sem jogador, entidades ou estruturas de gameplay.
- Sem LOD ou Occlusion Culling.
- Vértices armazenados em coordenadas de mundo em ponto flutuante; origem flutuante será considerada antes de ampliar o mundo para coordenadas muito distantes.


## Benchmark

`cargo run --release -- --benchmark` executa medições de CPU sem inicializar a janela ou a GPU. O programa mede geração do mundo e construção de malhas com os dois algoritmos em várias combinações de tamanho de chunk e raio. O resultado é CSV e usa a mediana de múltiplas execuções. O benchmark não mede upload, rasterização ou FPS; essas medições precisam ser feitas em execução gráfica.


## Geração de relevo

O modo `Flat` continua sendo o padrão para referência e benchmarks iniciais. O modo `Heightmap` produz colunas sólidas com alturas variáveis, usando ruído de valor 2D suavizado. A amostragem é baseada nas coordenadas globais X/Z e num seed configurável, não na coordenada local do chunk. Isso garante a mesma altura nos dois lados de uma fronteira e permite reproduzir o mesmo mapa com o mesmo seed. O parâmetro `layer_height` limita a altura máxima e determina quantas camadas verticais de chunks são necessárias.
