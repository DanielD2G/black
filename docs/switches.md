# Interruptores BLACK_*

Todos se leen del entorno al arrancar. Salvo que se diga otra cosa, `0` apaga, `1` enciende y cualquier otro valor deja el de por defecto. `tools/tests/test_switches.py` comprueba que esta lista coincide con el código, y que los interruptores de las cuatro primeras secciones llegan a la tablet a través de `tools/black_bench.py` o `tools/steam-test`. Quien añada o quite uno debe actualizar esta tabla.

## CPU y API de Windows

| Interruptor | Defecto | Para qué |
|---|---|---|
| `BLACK_PROCESSORS` | los del dispositivo | Procesadores que ve el juego. Con 5, Hades II gasta menos CPU. Queda igual hasta medir en otros juegos. |
| `BLACK_PARALLEL` | 1 | Hilos del juego en paralelo. `0` los turna en uno solo. |
| `BLACK_AFFINITY` | auto | Reparte los hilos según la velocidad de los núcleos. `off` o `0` lo deja al sistema. |
| `BLACK_TIER2` | 64 | Ejecuciones antes de optimizar una región. `0` desactiva el nivel 2, `eager` optimiza siempre. |
| `BLACK_N2_PARALLEL` | 1 | El código optimizado sigue en marcha entre llamadas a Windows. |
| `BLACK_N2_FLAGS` | 1 | Omite en cada salida los indicadores que nadie lee. Necesita `BLACK_N2_PARALLEL`. |
| `BLACK_N2_LOOPS` | 1 | Convierte por lotes los bucles escalares. |
| `BLACK_TSO` | según los hilos | Orden de memoria de x64. `0` nunca, `1` siempre, `full` con barreras completas, para diagnóstico. |
| `BLACK_TSO_ALIGNED` | 1 | Supone alineados los accesos escalares. `0` conserva la barrera en todos. |
| `BLACK_RELAY` | 0 | Recoloca el código traducido cuando deja de crecer. `always` no espera, para buscar errores. |
| `BLACK_AOT` | 1 | Guarda y reutiliza el código del nivel 2 entre arranques. |
| `BLACK_SHARED_BLOCKS` | 1 | Los hilos comparten la salida del compilador de nivel 1. |
| `BLACK_FLAT` | 1 | Memoria del juego en su misma dirección, si está libre. |
| `BLACK_CODE_REGION` | 1 | Junta el código generado en regiones grandes. |
| `BLACK_CODE_HUGE` | 0 | Páginas de 2 MB para esas regiones. Falta medirlo. |
| `BLACK_WORLD_FIFO` | 1 | El candado global atiende por orden de llegada. |
| `BLACK_WORLD_SPIN` | 1 | El siguiente en la cola del candado espera despierto un momento. |
| `BLACK_NATIVE_CRT` | 1 | Funciones de C propias en lugar de las traducidas. |
| `BLACK_FAST_CV` | 1 | Variables de condición sin el candado global. |
| `BLACK_FAST_WAITS` | 1 | Esperas de eventos y objetos sin el candado global. |
| `BLACK_FAST_OBJECTS` | 1 | Crear eventos y semáforos sin el candado global. |
| `BLACK_FAST_ADDRESS` | 1 | WaitOnAddress sin el candado global. |
| `BLACK_FAST_ALIGNED` | 1 | Familia `_aligned_malloc` sin el candado global. |
| `BLACK_FAST_LARGE_BLOCKS` | 1 | Bloques del montón de hasta 32 KB por la ruta rápida. `0` la limita a 16 KB. |
| `BLACK_FAST_MATH` | 1 | Funciones matemáticas de C por la ruta rápida. |
| `BLACK_FAST_STRSTR` | 1 | `strstr` por la ruta rápida. |
| `BLACK_FAST_SETJMP` | 1 | `setjmp` por la ruta rápida. |
| `BLACK_FAST_PARSE` | 1 | `strtod` y familia por la ruta rápida. |
| `BLACK_FAST_STDIO` | 1 | Lectura con `FILE` sin el candado global. |
| `BLACK_FAST_SHARED_FILES` | 1 | Archivos abiertos compartidos sin el candado global. |
| `BLACK_FAST_REGISTRY` | 1 | Consultas del registro sin el candado global. |
| `BLACK_FAST_CURSOR` | 1 | Cursor sin el candado global. |
| `BLACK_FAST_GLANCES` | 1 | Consultas de la ventana, el mando y la red sin el candado global mientras la respuesta vale. |
| `BLACK_FAST_BACKTRACE` | 1 | Captura de pilas sin el candado global. |
| `BLACK_FAST_SITES` | 1 | Mezcla más bits en la caché de llamadas importadas, para que choquen menos. |
| `BLACK_FAST_SITE_PAIRS` | 1 | Dos entradas por posición en esa caché. |
| `BLACK_AUDIO_DIRECT` | 1 | Entrega de audio sin el candado global. |

## Direct3D 11

| Interruptor | Defecto | Para qué |
|---|---|---|
| `BLACK_DEPTH_PRIME11` | 1 | Dibuja primero la profundidad de un pase. `0` nunca, `1` si compensa, `2` siempre que sea exacto, `3` solo los shaders del 2. |
| `BLACK_DEPTH_FIRST11` | 1 | Usa un pipeline aparte para esa profundidad. |
| `BLACK_DEPTH_SEED11` | 1 | El segundo pase de una escena empieza con la profundidad del primero. `0` nunca, `1` con muchos dibujos, `2` siempre que sea exacto, `3` la mitad del tiempo, para medir. |
| `BLACK_RECORD_THREAD11` | 1 | Graba en otro hilo los pases con muchos dibujos. `0` nunca, `2` todos. |
| `BLACK_SERIAL_FRAMES11` | 0 | `1` deja un solo cuadro en vuelo. |
| `BLACK_UNROLL11` | 0 | Pide al controlador desenrollar los bucles más cortos. |
| `BLACK_UNIFORM_CHECK` | gpu | Quién limita los búferes de constantes: `gpu`, `shader` o `both`. `gpu` cambia también las lecturas de D3D12 fuera de rango, ver `BLACK_BOUNDED12`. |

## Direct3D 12

| Interruptor | Defecto | Para qué |
|---|---|---|
| `BLACK_DEFER_GPU` | 1 | Graba el cuadro siguiente mientras la GPU dibuja este. |
| `BLACK_MERGE_SUBMITS` | 1 | Junta entregas consecutivas. |
| `BLACK_MERGE_BARRIERS` | 1 | Junta barreras consecutivas. |
| `BLACK_NARROW_BARRIERS12` | 0 | Barreras solo de cómputo a cómputo donde alcanza. |
| `BLACK_FREE_ORDER` | 1 | Ordena los accesos de shaders solo donde el programa pide una barrera. |
| `BLACK_DIRECTORY12` | 1 | Contesta sin el candado global consultas de vallas, vistas y descripciones. |
| `BLACK_FAST_COPY_DESCRIPTORS` | 1 | Copia de descriptores sin el candado global. |
| `BLACK_FAST_CLEAR_DEPTH` | 1 | ClearDepthStencilView sin el candado global. |
| `BLACK_DIRECT_PRESENT12` | 1 | Present sin el candado global. |
| `BLACK_QUEUE12` | 1 | Un hilo propio hace el trabajo de la cola. |
| `BLACK_FEED12` | 1 | Entrega parte de lo grabado antes de que la GPU se quede sin trabajo. |
| `BLACK_AHEAD12` | 1 | La cola libre adelanta lo que el programa está grabando. |
| `BLACK_ASYNC12` | 1 | Las colas de cómputo pueden adelantar a la de gráficos. |
| `BLACK_PACE12` | 2 | Entregas sin terminar que hacen esperar a los gráficos si hay cola de cómputo. `0` no espera. |
| `BLACK_CONVERT12` | 2:16 | `HILOS:ÓRDENES`: hilos que convierten listas cerradas y tamaño mínimo de lista. |
| `BLACK_HELD12` | el máximo | Entregas que puede tener preparadas un cuadro. `1` deja al procesador esperando. |
| `BLACK_ARRIVE12` | 1 | Un hilo propio activa los eventos de las vallas cuando la GPU llega. |
| `BLACK_PROMPT12` | 1 | Cada evento espera solo la entrega que trae su valor. |
| `BLACK_PSO_JOBS12` | 1 | Crea pipelines sin retener el candado global. |
| `BLACK_SETS12` | 1 | Conserva los conjuntos de descriptores entre entregas. |
| `BLACK_KEEP_SETS12` | 1 | No los olvida todos al destruir una vista o un búfer. |
| `BLACK_POOL_SETS12` | 1 | Reutiliza los conjuntos al reciclar su grupo. |
| `BLACK_ONE_HEAP_SET12` | 1 | Un solo conjunto para el montón de descriptores. |
| `BLACK_FLAT_MAP12` | 1 | Una sola lectura por descriptor elegido en el shader. `0` vuelve a dos. |
| `BLACK_DIRECT_SAMPLERS12` | 1 | Los samplers van directos, sin tabla intermedia. |
| `BLACK_DIRECT_IMAGES12` | automático | Lo mismo para las imágenes si el dispositivo tiene sitio. `1` lo fuerza y `0` lo impide. |
| `BLACK_SHARE12` | 1 | Los descriptores iguales del montón comparten elemento. |
| `BLACK_KNOWN12` | 1 | Recuerda lo ya comprobado de una tabla entre órdenes. |
| `BLACK_UPLOAD_STAMP12` | 1 | Vuelve a copiar una subida solo si pudo cambiar. |
| `BLACK_NO_RESIDENT` | 0 | `1` desactiva los descriptores residentes. En la tablet se pide con `BLACK_TEST_NO_RESIDENT=1`. |
| `BLACK_BOUNDED12` | 1 | La GPU limita las vistas de búferes en lugar del shader. Con `BLACK_UNIFORM_CHECK=gpu`, `0` añade los límites al shader pero no quita los de la GPU. |
| `BLACK_INDEX_LIMIT12` | 1 | Limita una vez el índice de un búfer estructurado. `0` comprueba cada campo. |
| `BLACK_WORD_RUNS12` | 1 | Lee juntas las palabras vecinas de un búfer. |
| `BLACK_SHARED_STRAIGHT12` | 1 | Accede sin saltos a la memoria compartida de un grupo. |
| `BLACK_WAVE_CONSTANT12` | 1 | Fija el tamaño de onda en el shader si el dispositivo tiene uno solo. |
| `BLACK_WAVE_REQUIRED12` | 0 | Pide además ese tamaño al controlador, para comparar. |
| `BLACK_LONE_GROUPS12` | 1 | Quita las barreras de los grupos que caben en una onda. |
| `BLACK_PLACED_UPLOADS` | 1 | Coloca los búferes de subida en la memoria del juego, sin copia. |
| `BLACK_TIGHT_UPLOADS` | 1 | Copia solo los rangos usados de los búferes de subida. |
| `BLACK_FORMAT_LIST12` | 1 | Declara los formatos de cada imagen para que Adreno la comprima. |
| `BLACK_ANY_VIEWS12` | 1 | Las vistas de un pipeline se eligen al dibujar. |
| `BLACK_LOOSE_STRIDES12` | 1 | Lo mismo con el paso de los vértices. En la Mac, 0. |
| `BLACK_DRAWN12` | 0 | Dibuja a través de una segunda imagen sin uso de almacenamiento. Pierde bloques en Adreno. |
| `BLACK_UNTILED12` | siempre | Vértices hasta los que un pase se dibuja sin mosaicos. `0` lo deja al controlador. |
| `BLACK_EXCHANGE12` | 1 | Presenta la última imagen sin copiarla, si la copia era exacta. |
| `BLACK_KEEP_DEPTH12` | 1 | No guarda la profundidad que un pase solo consulta. |
| `BLACK_KEEP_COLORS12` | 1 | Tampoco guarda el color que un pase no toca. |
| `BLACK_JOIN_PASSES12` | 1 | Une pases seguidos sobre los mismos destinos. |
| `BLACK_GATHER_PASSES12` | 1 | Reordena una lista cerrada para poder unir más pases. |
| `BLACK_DROP_COLOR12` | 1 | No guarda el color que se limpiará antes de leerse. |
| `BLACK_TILE_READ12` | 0 | Adelanta la lectura de un destino recién dibujado. |
| `BLACK_TILE_COPY12` | 0 | Adelanta copias de búferes fuera del pase. |
| `BLACK_TILE_RESOLVE12` | 0 | Resuelve las muestras dentro del pase cuando la imagen lo permite. |
| `BLACK_TILE_DEPTH12` | 0 | Descarta y limpia también los formatos que juntan profundidad y stencil. |
| `BLACK_TILE_SCOPE12` | 0 | No guarda la profundidad que se limpia entera después de una copia. |
| `BLACK_KEEP_PIPELINES` | 1024 | Pipelines compilados que se conservan. Del resto queda el SPIR-V compacto. |
| `BLACK_LIVE_PIPELINES` | 1024,240 | `CANTIDAD,LOTES`: pasada esa cantidad se sueltan los pipelines que llevan ese número de lotes sin usarse. Para pruebas. |
| `BLACK_PIPELINE_THREADS` | 2 | Hilos que compilan pipelines, de 0 a 2. |
| `BLACK_PIPELINE_LIBRARY` | 1 | Pipelines por partes, para el primer uso. |
| `BLACK_PIPELINE_PRELOAD` | 0 | Compila al arrancar los pipelines de la ejecución anterior. |
| `BLACK_EXPERIMENTAL_D3D12` | 0 | Permite crear un dispositivo de nivel 12_0. |
| `BLACK_VULKAN_LEGACY` | 0 | Usa VkRenderPass en lugar de dynamic rendering. |

`BLACK_TILE_READ12`, `COPY12`, `DEPTH12` y `SCOPE12` se midieron juntos en Hades II sin mejora (ver [legion.md](legion.md)). Con `BLACK_TILE_RESOLVE12`, del que no hay medida anotada, son los candidatos a retirarse.

## Presentación, medición y diagnóstico

| Interruptor | Defecto | Para qué |
|---|---|---|
| `BLACK_DISPLAY_MODE` | 1920x1080@60 | Modo de pantalla que ve el juego. |
| `BLACK_RENDER_SCALE` | 1 | Reduce ese modo. Solo a pedido: se mide a resolución nativa. |
| `BLACK_UPSCALE` | sin escalar | `surface`, `bilinear`, `cubic`, `fsr1` o `fsr1-fused`. |
| `BLACK_OUTPUT_SIZE` | el del juego | Tamaño final al escalar. |
| `BLACK_SHARPNESS` | 0.5 | Nitidez de FSR 1, de 0 a 1. |
| `BLACK_TARGET_FPS` | sin objetivo | Cuadros por segundo que se piden a la pantalla. |
| `BLACK_PACING` | 1 | `0` presenta cada cuadro en cuanto está listo. |
| `BLACK_FRAME_SLOTS` | 5 | Imágenes de presentación, de 3 a 5. |
| `BLACK_FRAME_USAGE` | 1 | Pide a Android imágenes comprimidas. |
| `BLACK_STEAM_WINDOW` | 1 | Ventana de sesión de Steam. |
| `BLACK_PERF` | 0 | Muestreador de CPU, ver [prof.md](prof.md). Enciende `BLACK_LOAD_STATS`. |
| `BLACK_PERF_HZ` | 997 | Frecuencia del muestreador. |
| `BLACK_PERF_MS` | la del muestreador | Duración de cada ventana. |
| `BLACK_LOAD_STATS` | 0 | Ventanas de cuadros, despachos y esperas. |
| `BLACK_LOAD_DETAIL` | 0 | Añade muestras de bloques y cuenta de llamadas. Frena el nivel 2. |
| `BLACK_LOAD_THREADS` | 1 | Reparte por hilo el tiempo de CPU de esas ventanas. |
| `BLACK_WORLD_SITES` | 0 | Quién toma el candado global durante la partida. |
| `BLACK_WORLD_FRAMES` | 0 | Uso del candado global en cada cuadro. |
| `BLACK_GPU_STATS` | 0 | Tiempo de GPU por pase. |
| `BLACK_GPU_FRAGMENTS` | 0 | Fragmentos por pase. Puede costar tiempo. |
| `BLACK_GPU_EXAM` | 0 | Quita por turnos partes de un pase de D3D11 para saber qué cuesta. La imagen sale mal. |
| `BLACK_D3D12_STATS` | 0 | Tiempos de D3D12 por cuadro. |
| `BLACK_IMAGE_STATS` | apagado | Una línea por cada imagen de D3D12. Lo enciende cualquier valor. |
| `BLACK_TIMELINE12` | 0 | Quién entrega, espera y presenta. Un número mayor que 1 muestra los cuadros que tarden esos milisegundos. |
| `BLACK_TRIAL12` | apagado | `MS:MÁSCARA,…` o `@ARCHIVO`: alterna mejoras durante la partida para compararlas. |
| `BLACK_SKIP12` | apagado | Omite por turnos dibujos de unos PSO, para saber qué cuestan. La imagen sale mal. |
| `BLACK_CHECK_IMAGES12` | 0 | Comprueba la lista corta de imágenes. `1` se detiene en un fallo y `2` solo cuenta. |
| `BLACK_PIPELINE_STATS` | 0 | Tiempos de creación de pipelines. |
| `BLACK_PRESENT_STATS` | 0 | Latencia de presentación y llamadas gráficas. |
| `BLACK_TIER2_STATS` | 0 | Resumen del nivel 2. |
| `BLACK_TIER2_TRANSITIONS` | 0 | Causas de cambio de nivel. |
| `BLACK_AOT_PROGRESS` | 0 | Avance de la precompilación. |
| `BLACK_HEAP_TRACE` | apagado | Una línea por cada montón de D3D12. Lo enciende cualquier valor. |
| `BLACK_PROFILE` | 0 | Contadores de bloques e instrucciones. |
| `BLACK_PROFILE_PDATA` | 1 | Guarda la tabla de funciones durante el informe de `BLACK_PROFILE`. |
| `BLACK_JIT_MAP` | sin archivo | Archivo con el código generado, para perfiladores. |
| `BLACK_LOG` | apagado | Traza de llamadas. `recent` guarda solo las últimas. En la tablet, `BLACK_TEST_TRACE=1`. |
| `BLACK_GUEST_DEBUG` | apagado | Mensajes del juego, mando y excepciones. Lo enciende cualquier valor. |
| `BLACK_STRICT_IMPORTS` | 0 | Se detiene en la primera función que falte. |
| `BLACK_SURVEY` | 0 | Nombra lo no compatible y sigue, incluidos los eventos de Steam con otro tamaño. Steamroid lo activa. En la tablet, `BLACK_TEST_SURVEY=1`. |
| `BLACK_SHADER_BATCH` | 0 | Reúne shaders rechazados en `BLACK_SHADER_FAILURE_DIR`. En la tablet, `BLACK_TEST_SHADER_BATCH=1`. |
| `BLACK_SHADER_FAILURE_DIR` | sin carpeta | Destino de esos shaders. |
| `BLACK_CS_ONLY` | 0 | Limita esa recogida a compute. En la tablet, `BLACK_TEST_CS_ONLY=1`. |
| `BLACK_CS_MASK12` | sin filtro | Limita esa recogida a unas capacidades DXIL, en hexadecimal. En la tablet, `BLACK_TEST_CS_MASK12`. |
| `BLACK_SHADER_DUMP_DIR` | sin carpeta | Guarda el SPIR-V de cada PSO. En la tablet, `BLACK_SHADER_DUMP12=1`. |
| `BLACK_SHADER_DUMP_ONLY` | todos | Primeros ocho dígitos de los PSO que se guardan. |
| `BLACK_IMAGE_DUMP_DIR` | sin carpeta | Copia los destinos antes de un PSO elegido. En la tablet, `BLACK_IMAGE_DUMP12=1`. |
| `BLACK_FRAME_DIR` | sin carpeta | Capturas de cuadros. En la tablet, `BLACK_TEST_FRAMES=1`. |

## Entorno que preparan las herramientas

No se eligen a mano. Los ponen `tools/steam-test`, `tools/android-test` o la aplicación.

| Interruptor | Defecto | Para qué |
|---|---|---|
| `BLACK_GAME_ROOT` | sin juego | Carpeta del juego. Va junto con el siguiente. |
| `BLACK_GAME_EXE` | sin juego | Ejecutable relativo a esa carpeta. |
| `BLACK_GAME_ARGS` | vacío | Argumentos del juego. |
| `BLACK_PROGRAM_DATA` | sin carpeta | ProgramData del juego. |
| `BLACK_USER_FILES` | sin carpeta | Carpeta `steamuser` del prefijo, con las partidas de DroidDeck. Se leen a memoria. Con `BLACK_SAVE_DIR` también se escriben, y si no existe Black la crea. |
| `BLACK_SAVE_DIR` | sin carpeta | Diario y respaldos de las partidas de un juego, ver [saves.md](saves.md). Sin ella no se guarda nada en disco. En la tablet, `BLACK_TEST_SAVES=1` o `shared`. |
| `BLACK_SAVE_SHARED` | 1 | `0` usa una copia propia en vez de las partidas del prefijo. |
| `BLACK_CRT_DIR` | sin carpeta | Bibliotecas de C de Microsoft. |
| `BLACK_STEAM_GAPS` | `0` | Con `1`, una función o interfaz de Steam que falta responde cero y queda en el registro, en vez de cerrar el juego. |
| `BLACK_STEAM_ROOT` | sin Steam | Instalación de Steam. |
| `BLACK_STEAM_PID` | sin Steam | Proceso de Steam. |
| `BLACK_SHADER_CACHE` | la del sistema | Carpeta de la caché de shaders. Vacío la desactiva. |
| `BLACK_AOT_DIR` | junto a la de shaders | Carpeta del código del nivel 2. |
| `BLACK_PERF_DIR` | la actual | Carpeta de `black.perf`. |
| `BLACK_LOCAL_GPU` | 1 | `0` envía los gráficos a otro proceso o los deja fuera de pantalla. |
| `BLACK_OFFSCREEN` | 0 | Dibuja sin ventana. |
| `BLACK_PRESENT_FD` | sin conexión | Conexión con la ventana de Android. |
| `BLACK_PRESENT_UID` | sin conexión | Usuario dueño de esa ventana. |
| `BLACK_IOSURFACE` | sin conexión | Lo mismo en la Mac. |
| `BLACK_MAX_BLOCKS` | sin límite con nivel 2 | Bloques antes de detener la ejecución. |
| `BLACK_NET` | 0 | Permite la red. |
| `BLACK_EXPERIMENTAL_AVX` | 0 | Anuncia AVX. `tools/steam-test` siempre lo enciende. |

## Solo laboratorio y Mac

| Interruptor | Defecto | Para qué |
|---|---|---|
| `BLACK_LAB_DIR` | sin carpeta | Envía los gráficos al receptor de laboratorio. |
| `BLACK_LAB_CAPTURE` | sin carpeta | Capturas completas. |
| `BLACK_LAB_BUFFERED11` | 0 | Tres imágenes en el receptor de D3D11. |
| `BLACK_LAB_COOPERATIVE12` | 0 | Receptor de D3D12 cooperativo. |
| `BLACK_LAB_PAD` | 0 | Mando de prueba. |
| `BLACK_LAB_PROFILE11` | 0 | Tiempos del receptor de D3D11. |
| `BLACK_LAB_SINGLE_DISPATCH` | apagado | Un despacho por mensaje. Lo enciende cualquier valor. |
| `BLACK_LAB_SINGLE_QUERY` | apagado | Una consulta por mensaje. Lo enciende cualquier valor. |
| `BLACK_GPU_OPS` | vacío | `list` nombra cada operación de `BLACK_GPU_STATS`. |
| `BLACK_GPU_SPANS` | 0 | Cuándo corre cada pase de un cuadro de cada N. Necesita `BLACK_GPU_STATS`. |
| `BLACK_SHADER_SWAP_DIR` | sin carpeta | Shaders de repuesto que elige `BLACK_TRIAL12`. |
| `BLACK_DUMP11` | sin carpeta | Escribe un cuadro de D3D11 cuando aparece allí un archivo `go`. |
| `BLACK_FRAME12` | sin carpeta | Graba un cuadro de D3D12, ver [frame12.md](frame12.md). |
| `BLACK_FRAME12_AT` | con `go` | Cuadro en que empieza la grabación, o `all`. |
| `BLACK_FRAME12_OUT` | sin carpeta | Destino de la imagen al repetir un cuadro. |
| `BLACK_STORE_RESUME` | 1 | Escribir en una página vigilada no abandona el código traducido. |
| `BLACK_VULKAN_PROFILE` | sin límite | `adreno840` recorta la Mac a lo que ofrece esa GPU. |
| `BLACK_VULKAN_SOFTWARE` | 0 | Acepta un Vulkan por software. |
| `BLACK_DXIL` | dxil-spirv | `black` usa el traductor propio de DXIL. |
| `BLACK_EXPERIMENTAL_SM66` | 0 | Anuncia Shader Model 6.6 en los perfiles de prueba. |
| `BLACK_TRACE` | apagado | Traza cada instrucción. Lo enciende cualquier valor. |
| `BLACK_STOP_IMPORT_PREFIX` | sin parada | Se detiene antes de una función con ese prefijo. |
| `BLACK_STOP_IMPORT_ARG1` | sin filtro | Exige además ese texto como primer argumento. |

## Compilación y pruebas de Rust

| Interruptor | Para qué |
|---|---|
| `BLACK_MOLTENVK_DIR`, `BLACK_VULKAN_HEADERS`, `BLACK_TESS_DIR`, `BLACK_FIXED_COMPUTE_DIR`, `BLACK_VULKAN_SHIM` | Rutas que lee `build.rs`. |
| `BLACK_DXBC_BUILD`, `BLACK_DXIL_BUILD` | Huellas de los traductores, puestas por `build.rs` para invalidar la caché. |
| `BLACK_AOT_CASES`, `BLACK_DIFF_CASES`, `BLACK_DIFF_SEED`, `BLACK_FUZZ_PROGRAMS`, `BLACK_FUZZ_SEED` | Tamaño y semilla de las pruebas aleatorias. |
| `BLACK_TEST_FAILURES` | Proceso hijo de la prueba de conjuntos que fallan. |
| `BLACK_REAL_CASE`, `BLACK_REAL_LIMIT`, `BLACK_REAL_SEED`, `BLACK_REAL_RETRY_SEED` | Prueba diferencial con código real. |
| `BLACK_BENCH_FILE`, `BLACK_BENCH_PE`, `BLACK_MEASURE_CONTENDED`, `BLACK_MEASURE_FAR`, `BLACK_MEASURE_LOCKED` | Mediciones. |
| `BLACK_COVERAGE`, `BLACK_COVERAGE_AT`, `BLACK_CPU_INVENTORY`, `BLACK_CONTRACT_INVENTORY` | Inventarios de instrucciones y funciones. |
| `BLACK_REPLAY_DIR`, `BLACK_REPLAY_PSO`, `BLACK_SIGNED_PE`, `BLACK_TIMESTAMP_PE` | Entradas de pruebas manuales. |
| `BLACK_TEST_FATAL_PROBE`, `BLACK_TEST_PRIOR_HANDLERS` | Marcan el proceso hijo de una prueba. |

## Retirados

Las herramientas los aceptaban, pero ya no los lee nadie: `BLACK_FRAME_TIMES`, `BLACK_N2_ROUTE`, `BLACK_ROUTE_STATS` y `BLACK_THREAD_POLICY`. `BLACK_SPLIT_ACQUIRE` solo aparece en el historial.
