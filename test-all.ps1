[CmdletBinding()]
param(
    [ValidateRange(1, 1000)]
    [int]$Repeats = 20
)

$ProjectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$ReportPath = Join-Path $ProjectRoot "benchmark_report.json"
$CsvFiles = @(
    "benchmark_results.csv",
    "benchmark_partial_update.csv",
    "benchmark_boundary_update.csv",
    "benchmark_multi_chunk_update.csv",
    "benchmark_parallel_results.csv",
    "benchmark_parallel_world.csv",
    "benchmark_terrain_profiles.csv",
    "benchmark_build_destroy.csv",
    "benchmark_streaming.csv",
    "benchmark_stability.csv",
    "benchmark_rendering.csv",
    "benchmark_memory.csv",
    "benchmark_gpu_update_results.csv"
)
$BenchmarkSections = @(
    @{
        Key = "full_meshing"
        File = "benchmark_results.csv"
        Description = "Full-world mesh construction CPU timing and generated geometry."
    },
    @{
        Key = "partial_update"
        File = "benchmark_partial_update.csv"
        Description = "CPU remeshing time after changing one block inside a chunk."
    },
    @{
        Key = "boundary_update"
        File = "benchmark_boundary_update.csv"
        Description = "CPU remeshing time for a changed chunk and its loaded face-neighbors."
    },
    @{
        Key = "multi_chunk_update"
        File = "benchmark_multi_chunk_update.csv"
        Description = "CPU remeshing after a batch of block edits distributed across 16 distinct chunks."
    },
    @{
        Key = "parallel_meshing"
        File = "benchmark_parallel_results.csv"
        Description = "Sequential and parallel mesh construction with different worker counts."
    },
    @{
        Key = "parallel_world_generation_and_remeshing"
        File = "benchmark_parallel_world.csv"
        Description = "Parallel chunk generation and CPU mesh reconstruction across worker counts."
    },
    @{
        Key = "terrain_profiles"
        File = "benchmark_terrain_profiles.csv"
        Description = "CPU meshing across flat, rolling, steep, terraced, cave, random and checkerboard terrain geometries."
    },
    @{
        Key = "build_destroy"
        File = "benchmark_build_destroy.csv"
        Description = "Block placement and removal, with walls contained in one chunk or crossing a chunk boundary."
    },
    @{
        Key = "streaming"
        File = "benchmark_streaming.csv"
        Description = "High-speed moving-region streaming across 1/2/4/8 workers, recording queued/active workload, cancellations, stale results, per-step latency and final drain."
    },
    @{
        Key = "stability"
        File = "benchmark_stability.csv"
        Description = "Sustained world regeneration, block edits and remeshing stress test with process-memory sampling."
    },
    @{
        Key = "rendering"
        File = "benchmark_rendering.csv"
        Description = "Offscreen GPU terrain render-pass timing for several visible-region sizes and meshing algorithms."
    },
    @{
        Key = "ram_usage"
        File = "benchmark_memory.csv"
        Description = "Sampled process resident memory while full chunk meshes are constructed."
    },
    @{
        Key = "gpu_update"
        File = "benchmark_gpu_update_results.csv"
        Description = "CPU mesh building, GPU buffer creation, upload submission and wait timings."
    }
)
$CompletedSteps = @()

function Invoke-CargoStep {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Name,

        [Parameter(Mandatory = $true)]
        [string[]]$Arguments
    )

    Write-Host ""
    Write-Host "=== $Name ===" -ForegroundColor Cyan
    Write-Host ("cargo " + ($Arguments -join " "))

    & cargo @Arguments
    $ExitCode = $LASTEXITCODE

    if ($ExitCode -ne 0) {
        throw "A etapa '$Name' falhou. Codigo de saida: $ExitCode."
    }

    $script:CompletedSteps += [pscustomobject]@{
        name = $Name
        command = "cargo " + ($Arguments -join " ")
        status = "passed"
    }
}

function Convert-CsvValue {
    param([AllowNull()][string]$Value)

    if ([string]::IsNullOrWhiteSpace($Value)) {
        return $null
    }

    $IntegerValue = 0L
    if ([long]::TryParse(
        $Value,
        [System.Globalization.NumberStyles]::Integer,
        [System.Globalization.CultureInfo]::InvariantCulture,
        [ref]$IntegerValue
    )) {
        return $IntegerValue
    }

    $FloatValue = 0.0
    if ([double]::TryParse(
        $Value,
        [System.Globalization.NumberStyles]::Float,
        [System.Globalization.CultureInfo]::InvariantCulture,
        [ref]$FloatValue
    )) {
        return $FloatValue
    }

    if ($Value -eq "true") { return $true }
    if ($Value -eq "false") { return $false }

    return $Value
}

function Import-BenchmarkSection {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Key,

        [Parameter(Mandatory = $true)]
        [string]$FileName,

        [Parameter(Mandatory = $true)]
        [string]$Description
    )

    $CsvPath = Join-Path $ProjectRoot $FileName
    if (-not (Test-Path -LiteralPath $CsvPath -PathType Leaf)) {
        throw "Arquivo de benchmark nao encontrado: $FileName."
    }

    $CsvRows = @(Import-Csv -LiteralPath $CsvPath)
    if ($CsvRows.Count -eq 0) {
        throw "O CSV esta vazio ou contem somente o cabecalho: $FileName."
    }

    $Headers = @($CsvRows[0].PSObject.Properties.Name)
    foreach ($RequiredColumn in @(
        "terrain_mode", "terrain_seed",
        "world_width_blocks", "world_depth_blocks", "world_height_blocks",
        "chunk_size", "chunks_x", "chunks_z", "chunks_y"
    )) {
        if ($Headers -notcontains $RequiredColumn) {
            throw "A secao '$Key' nao possui a coluna obrigatoria '$RequiredColumn'."
        }
    }

    $NormalizedRows = @(
        foreach ($CsvRow in $CsvRows) {
            $Record = [ordered]@{}
            foreach ($Property in $CsvRow.PSObject.Properties) {
                $Record[$Property.Name] = Convert-CsvValue -Value ([string]$Property.Value)
            }
            [pscustomobject]$Record
        }
    )

    foreach ($Row in $NormalizedRows) {
        if ([string]$Row.terrain_mode -ne $script:ExpectedTerrainMode) {
            throw "Terreno incorreto em '$FileName': esperado '$($script:ExpectedTerrainMode)', encontrado '$($Row.terrain_mode)'. O relatorio nao sera gerado."
        }
        if ([long]$Row.terrain_seed -ne [long]$script:ExpectedTerrainSeed) {
            throw "Seed incorreta em '$FileName': esperado '$($script:ExpectedTerrainSeed)', encontrado '$($Row.terrain_seed)'. O relatorio nao sera gerado."
        }

        if ([long]$Row.world_width_blocks -ne 128 -or
            [long]$Row.world_depth_blocks -ne 128 -or
            [long]$Row.world_height_blocks -ne [long]$script:ExpectedWorldHeight) {
            throw "Dimensoes do mundo incorretas em '$FileName': esperado 128 x 128 x $($script:ExpectedWorldHeight), encontrado $($Row.world_width_blocks) x $($Row.world_depth_blocks) x $($Row.world_height_blocks)."
        }

        $ChunkSize = [long]$Row.chunk_size
        if ([long]$Row.chunks_x * $ChunkSize -ne [long]$Row.world_width_blocks -or
            [long]$Row.chunks_z * $ChunkSize -ne [long]$Row.world_depth_blocks -or
            [long]$Row.chunks_y * $ChunkSize -ne [long]$Row.world_height_blocks) {
            throw "Dimensoes nao correspondem ao tamanho dos chunks em '$FileName': chunk $ChunkSize; grade $($Row.chunks_x)x$($Row.chunks_z)x$($Row.chunks_y)."
        }

        $ExpectedChunkCount = [long]$Row.chunks_x * [long]$Row.chunks_z * [long]$Row.chunks_y
        if ($Headers -contains "chunks" -and [long]$Row.chunks -ne $ExpectedChunkCount) {
            throw "Quantidade de chunks inconsistente em '$FileName': esperado $ExpectedChunkCount, encontrado $($Row.chunks)."
        }
        if ($Headers -contains "total_chunks" -and [long]$Row.total_chunks -ne $ExpectedChunkCount) {
            throw "Quantidade de chunks inconsistente em '$FileName': esperado $ExpectedChunkCount, encontrado $($Row.total_chunks)."
        }
    }

    $ContainsSbgm = $false
    foreach ($Row in $NormalizedRows) {
        foreach ($Property in $Row.PSObject.Properties) {
            if ($Property.Value -is [string] -and $Property.Value -eq "sbgm") {
                $ContainsSbgm = $true
            }
        }
    }

    $RequiresMeshingAlgorithms = $Key -in @(
        "full_meshing", "partial_update", "boundary_update", "multi_chunk_update",
        "parallel_meshing", "parallel_world_generation_and_remeshing", "ram_usage",
        "gpu_update", "terrain_profiles", "build_destroy", "rendering"
    )
    if ($RequiresMeshingAlgorithms -and -not $ContainsSbgm) {
        throw "A secao '$Key' nao contem resultados do SBGM: $FileName."
    }

    return [ordered]@{
        description = $Description
        source_file = $FileName
        row_count = $NormalizedRows.Count
        columns = $Headers
        rows = $NormalizedRows
    }
}

function Get-HardwareMetadata {
    $Info = [ordered]@{
        operating_system = [Environment]::OSVersion.VersionString
        architecture = $(if ([Environment]::Is64BitOperatingSystem) { "x64" } else { "x86" })
        logical_processors = [Environment]::ProcessorCount
        processor = $null
        total_physical_ram_bytes = $null
        gpu_adapters = @()
    }

    if (Get-Command Get-CimInstance -ErrorAction SilentlyContinue) {
        try {
            $Cpu = Get-CimInstance -ClassName Win32_Processor | Select-Object -First 1
            if ($null -ne $Cpu) {
                $Info.processor = $Cpu.Name
            }

            $Computer = Get-CimInstance -ClassName Win32_ComputerSystem
            if ($null -ne $Computer) {
                $Info.total_physical_ram_bytes = [long]$Computer.TotalPhysicalMemory
            }

            $Info.gpu_adapters = @(
                Get-CimInstance -ClassName Win32_VideoController |
                    ForEach-Object { $_.Name }
            )
        }
        catch {
            # Hardware metadata is supplementary; benchmark results remain valid.
            $Info.hardware_query_warning = $_.Exception.Message
        }
    }

    return $Info
}

Push-Location $ProjectRoot
try {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "Cargo nao foi encontrado. Instale o Rust e abra um terminal com cargo no PATH."
    }

    $TerrainModeInput = if ([string]::IsNullOrWhiteSpace($env:TERRAIN_MODE)) { "procedural" } else { $env:TERRAIN_MODE.Trim().ToLowerInvariant() }
    if ($TerrainModeInput -eq "procedural") { $TerrainMode = "heightmap" }
    elseif ($TerrainModeInput -in @("flat", "heightmap")) { $TerrainMode = $TerrainModeInput }
    else { throw "TERRAIN_MODE invalido: '$TerrainModeInput'. Use flat, heightmap ou procedural." }

    [uint32]$TerrainSeed = 2026
    if (-not [string]::IsNullOrWhiteSpace($env:TERRAIN_SEED)) {
        $ParsedSeed = [uint32]0
        if (-not [uint32]::TryParse($env:TERRAIN_SEED, [ref]$ParsedSeed)) {
            throw "TERRAIN_SEED invalida. Informe um inteiro entre 0 e 4294967295."
        }
        $TerrainSeed = $ParsedSeed
    }

    $TerrainHeight = $null
    if ($TerrainMode -eq "heightmap") {
        [int]$TerrainHeight = 64
        if (-not [string]::IsNullOrWhiteSpace($env:BENCHMARK_TERRAIN_HEIGHT)) {
            $ParsedHeight = 0
            if (-not [int]::TryParse($env:BENCHMARK_TERRAIN_HEIGHT, [ref]$ParsedHeight)) {
                throw "BENCHMARK_TERRAIN_HEIGHT invalida. Informe um inteiro entre 1 e 512."
            }
            $TerrainHeight = $ParsedHeight
        }
        if ($TerrainHeight -lt 1 -or $TerrainHeight -gt 512) {
            throw "BENCHMARK_TERRAIN_HEIGHT deve ficar entre 1 e 512."
        }
        if ($TerrainHeight -lt 64) {
            throw "O conjunto completo de benchmarks exige BENCHMARK_TERRAIN_HEIGHT de pelo menos 64 para manter dimensoes equivalentes nos testes de chunks 8, 16 e 32 e tres camadas verticais nos testes de atualizacao."
        }
    }

    # Define explicitamente o ambiente herdado por todos os processos Cargo,
    # incluindo os workers filhos do benchmark de memoria.
    $env:TERRAIN_MODE = $TerrainMode
    $env:TERRAIN_SEED = [string]$TerrainSeed
    if ($TerrainMode -eq "heightmap") {
        $env:BENCHMARK_TERRAIN_HEIGHT = [string]$TerrainHeight
    }
    else {
        Remove-Item Env:BENCHMARK_TERRAIN_HEIGHT -ErrorAction SilentlyContinue
    }

    $script:ExpectedTerrainMode = $TerrainMode
    $script:ExpectedTerrainSeed = $TerrainSeed
    $script:ExpectedWorldHeight = if ($TerrainMode -eq "heightmap") { $TerrainHeight } else { 64 }

    if (($script:ExpectedWorldHeight % 32) -ne 0) {
        throw "BENCHMARK_TERRAIN_HEIGHT deve ser multiplo de 32 para manter a mesma altura fisica ao comparar chunks 8, 16 e 32."
    }

    Write-Host "Projeto: $ProjectRoot"
    Write-Host "Repeticoes dos benchmarks: $Repeats"
    Write-Host "Terreno: $TerrainMode | seed: $TerrainSeed | altura maxima: $TerrainHeight"
    Write-Host "TERRAIN_MODE enviado aos processos Cargo: $env:TERRAIN_MODE"

    # Formata o codigo e confirma que nao restaram diferencas de formatacao.
    Invoke-CargoStep -Name "Formatar codigo Rust" -Arguments @("fmt", "--all")
    Invoke-CargoStep -Name "Verificar formatacao" -Arguments @("fmt", "--all", "--", "--check")

    # Testes automatizados e validacao de compilacao.
    Invoke-CargoStep -Name "Testes automatizados" -Arguments @("test", "--all-targets")
    Invoke-CargoStep -Name "Verificacao de compilacao" -Arguments @("check", "--all-targets")
    Invoke-CargoStep -Name "Build Release" -Arguments @("build", "--release", "--bin", "teste_craicao")

    # Remove resultados de execucoes anteriores para impedir mistura de dados.
    Remove-Item -LiteralPath $ReportPath -Force -ErrorAction SilentlyContinue
    foreach ($CsvFile in $CsvFiles) {
        Remove-Item -LiteralPath (Join-Path $ProjectRoot $CsvFile) -Force -ErrorAction SilentlyContinue
    }

    # Executa todos os benchmarks, inclusive RAM e GPU.
    Invoke-CargoStep -Name "Todos os benchmarks (CPU, terreno, edicao, streaming, estabilidade, paralelo, RAM e GPU)" -Arguments @(
        "run", "--release", "--", "--benchmark-all", "--repeats", $Repeats.ToString()
    )

    # Importa cada CSV para uma secao nomeada. As colunas numericas sao convertidas
    # em numeros JSON, preservando cada benchmark com seu proprio esquema.
    Write-Host ""
    Write-Host "=== Consolidar resultados ===" -ForegroundColor Cyan
    $Results = [ordered]@{}
    foreach ($Section in $BenchmarkSections) {
        $Results[$Section.Key] = Import-BenchmarkSection -Key $Section.Key -FileName $Section.File -Description $Section.Description
        Write-Host ("[OK] " + $Section.Key + ": " + $Results[$Section.Key].row_count + " linhas") -ForegroundColor Green
    }

    $Report = [ordered]@{
        format = "teste_craicao_benchmark_report"
        schema_version = 6
        generated_at_utc = [DateTime]::UtcNow.ToString("o")
        project = "Teste_craicao"
        repetitions = $Repeats
        terrain = [ordered]@{
            mode = $TerrainMode
            seed = $TerrainSeed
            max_height = $TerrainHeight
        }
        world = [ordered]@{
            width_blocks = 128
            depth_blocks = 128
            height_blocks = $script:ExpectedWorldHeight
            voxel_count = [long]128 * 128 * [long]$script:ExpectedWorldHeight
            dimensions_are_identical_across_chunk_sizes = $true
            compared_chunk_sizes = @(8, 16, 32)
        }
        algorithms = @("face_culling", "greedy", "binary_greedy", "sbgm")
        hardware = Get-HardwareMetadata
        validation = [ordered]@{
            all_passed = $true
            steps = $CompletedSteps
        }
        methodology = [ordered]@{
            numeric_csv_fields_are_json_numbers = $true
            each_benchmark_has_a_separate_named_section = $true
            ram_peak_is_sampled_process_resident_memory = $true
            gpu_memory_is_buffer_size_estimate_not_total_vram = $true
            same_physical_world_dimensions_for_chunk_size_comparisons = $true
            streaming_uses_one_fixed_stress_trace_per_worker_count = $true
            streaming_worker_counts = @(1, 2, 4, 8)
            streaming_moves_four_chunks_per_step = $true
            streaming_burst_tests_queue_backpressure = $true
            streaming_generation_queue_capacity = 2048
            note = "All chunk-size comparisons use the same 128 x 128 x world-height block region. CSV rows include world dimensions and chunk counts so the report can verify equivalent physical workloads. Streaming runs one deterministic high-speed trace and one bounded-queue saturation burst for each worker count; --repeats does not multiply those scenarios."
        }
        benchmarks = $Results
    }

    $Json = $Report | ConvertTo-Json -Depth 12
    Set-Content -LiteralPath $ReportPath -Value $Json -Encoding UTF8

    # Reabre o relatorio para validar JSON e conferir se todas as secoes estao presentes.
    $ParsedReport = Get-Content -LiteralPath $ReportPath -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($ParsedReport.schema_version -ne 5) {
        throw "O relatorio JSON nao passou na validacao do schema."
    }
    foreach ($Section in $BenchmarkSections) {
        if ($null -eq $ParsedReport.benchmarks.PSObject.Properties[$Section.Key]) {
            throw "A secao '$($Section.Key)' nao foi encontrada no relatorio final."
        }
    }

    # Os CSVs sao intermediarios; o usuario recebe somente o relatorio consolidado.
    foreach ($CsvFile in $CsvFiles) {
        Remove-Item -LiteralPath (Join-Path $ProjectRoot $CsvFile) -Force
    }

    Write-Host ""
    Write-Host "RELATORIO UNICO GERADO E VALIDADO:" -ForegroundColor Green
    Write-Host $ReportPath -ForegroundColor Green
    Write-Host "Todas as treze categorias estao separadas dentro de benchmark_report.json."
}
catch {
    Write-Host ""
    Write-Host "TESTE INTERROMPIDO: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
finally {
    Pop-Location
}
