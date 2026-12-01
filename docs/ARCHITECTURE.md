# Arquitetura inicial

Este documento registra as decisões da primeira versão do protótipo. O escopo atual é um mundo plano e estático, sem jogador, inimigos ou estruturas.

## Responsabilidades

- `world`: mantém os dados lógicos dos blocos e o registro de chunks carregados.
- `mesh`: converte os dados de um chunk em vértices e índices.
- `renderer`: mantém os recursos da GPU, renderiza uma malha por chunk e desenha a grade de bordas dos chunks.
- `app`: inicializa janela, superfície gráfica, entrada e ciclo principal.
- `debug`: expõe métricas simples durante os testes.

Os dados do mundo não armazenam buffers da GPU. A camada de renderização recebe uma malha pronta e cria os buffers necessários.

## Coordenadas

O mundo usa uma grade tridimensional inteira:

- X e Z: eixos horizontais.
- Y: eixo vertical.
- Cada chunk mede 16 × 16 × 16 blocos.
- O índice linear dos dados é `x + 16 * (z + 16 * y)`.

A conversão de coordenadas globais utiliza divisão e resto euclidianos. Assim, uma posição global negativa também resulta em coordenadas locais entre 0 e 15.

## Dados de um chunk

Cada chunk armazena 4.096 identificadores de bloco em um vetor contíguo. O identificador `Air` representa espaço vazio e `Ground` representa o bloco sólido usado pelo terreno inicial.

A estrutura não cria objetos independentes por bloco.

## Gerenciamento do mundo

O mundo utiliza um `HashMap<ChunkCoord, Chunk>` para localizar chunks pelas coordenadas inteiras. A estrutura não assume que o mundo completo terá dimensões fixas.

A primeira geração cria uma região de 9 × 9 chunks, de coordenadas -4 a 4 nos eixos X e Z. Cada chunk recebe uma camada de blocos em Y global igual a zero.

## Construção da malha

A malha é construída por chunk. Para cada bloco sólido, o mesher testa seus seis vizinhos e cria apenas as faces sem um bloco sólido adjacente.

A consulta de vizinhos passa pelo gerenciador do mundo, portanto também funciona nas bordas entre chunks. Isso evita que faces internas sejam geradas somente porque a fronteira entre chunks foi atravessada.

A implementação atual usa face culling. Greedy Meshing ainda não foi adicionado; ele será avaliado após validar a versão mais simples.

## Renderização

Cada chunk com geometria recebe um vertex buffer e um index buffer na GPU. Todos os chunks reutilizam o mesmo pipeline, shader, layout de vértice e uniforme de câmera.

A grade de bordas é gerada separadamente como uma única lista de linhas 3D. As arestas verticais e os planos horizontais que separam as camadas de chunks são consolidados em um único vertex buffer e enviados em uma única chamada de desenho. O pipeline usa o mesmo uniforme de câmera, respeita o teste de profundidade e não grava no buffer de profundidade, permitindo que o terreno oculte as linhas que estiverem atrás dele.

Quando a configuração do mundo muda, o buffer de bordas é reconstruído junto com as malhas dos chunks. Sua memória de vértices é incluída na estimativa dos buffers de geometria da GPU.

A câmera atualiza somente o uniforme de transformação. A movimentação da câmera não reconstrói as malhas nem a grade de bordas.

## Limitações intencionais desta versão

- Região inicial fixa de 9 × 9 chunks.
- Sem streaming ou descarregamento dinâmico.
- Sem salvamento em disco.
- Sem edição de blocos.
- Sem LOD ou Occlusion Culling.
- Sem Greedy Meshing.
- Vértices armazenados em coordenadas de mundo em ponto flutuante; origem flutuante será considerada antes de ampliar o mundo para coordenadas muito distantes.
