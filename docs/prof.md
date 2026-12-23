# Perfilador

`BLACK_PERF=1` activa un muestreador de CPU dentro de Black. `tools/prof` lo lanza, lo resume y compara corridas. Con el interruptor apagado no se ejecuta nada nuevo en ninguna ruta.

## Uso

```sh
tools/prof record --label lua -- target/lua/luaS.exe      # Mac: ejecuta y resume
tools/prof record --label hades --gpu --legion "$SERIAL" hades --display --seconds 170
tools/prof report                                          # última corrida
tools/prof report .local/cycles/20261217-213748-xxxx.log  # registro con "perf saved"
tools/prof diff RUN_A RUN_B                                # delta y veredicto de ruido
tools/prof focus RUN 'dispatch_locked'                     # llamadores y llamados
```

`--legion` pasa el resto de argumentos a `tools/legion-cycle` y respeta su bloqueo. Para el recorrido con mando de `pass.sh`, basta con añadir `BLACK_PERF=1` al entorno y luego ejecutar `tools/prof report` sobre el registro del ciclo. `steam-test` comprime `black.perf` en la tablet, lo trae a `.local/perf/` y escribe `perf saved RUTA` en el registro.

`--after S` y `--before S` limitan el muestreo a un intervalo en segundos desde el arranque. `--min-draws N` descarta las ventanas de cuadros con menos dibujos por cuadro, por ejemplo menús. `--gpu` añade `BLACK_GPU_STATS=1 BLACK_PRESENT_STATS=1`. `--hz N` cambia la frecuencia pedida (997 por defecto).

## Salida

Cada corrida vive en `.local/prof/<id>/`:

- `summary.md` es el resumen en texto. Es lo primero que conviene leer. Las tablas indican sus unidades, y cada recorte termina con `TRUNCATED: n ... omitted`.
- `summary.json` contiene los mismos datos con el esquema `black-prof/1`.
- `stacks.folded` son las pilas plegadas para speedscope, inferno o flamegraph.pl.
- `trace.json` es una traza de Chrome que se abre en ui.perfetto.dev. Lleva la CPU por segundo, el desglose por hilo y las ventanas de cuadros.
- `black.perf` y `run.log` son las entradas sin procesar.

El resumen separa el arranque, los cuadros y la GPU de la CPU por función:

- **Arranque**: `ready_ms` y `elapsed_ms`.
- **Cuadros**: FPS con intervalo de confianza del 95 % entre ventanas, y percentiles del intervalo de presentación. Por cuadro, los ms de CPU, grabación, ejecución, publicación y traducción.
- **GPU**: mediana por pase.
- **CPU**: se muestra de dos maneras. *Owner* atribuye cada muestra al primer marco de Black al subir por la pila, así el tiempo del driver o de libc queda dentro del subsistema que lo pidió. *Leaf layer* dice dónde corría la instrucción.
- **Hilos**: CPU por hilo, con su hilo invitado.
- **Funciones**: las del juego van por `módulo+rva` de la función, según `.pdata`, con el bloque más caliente y la parte en tier 2. Las del anfitrión se simbolizan con `llvm-symbolizer` sobre el binario local, que se reconoce por su tamaño (`--binary` para forzarlo).

`diff` compara FPS, percentiles, ms por cuadro, GPU, participación por capa y funciones. Marca `noise` cuando el cambio cae dentro del intervalo del 95 %. Para los FPS se usa la varianza entre ventanas, y para las participaciones, el error binomial de las muestras.

## Funcionamiento y costo

`ITIMER_PROF` cuenta la CPU de todo el proceso y entrega cada vencimiento al hilo que la consumió. Los hilos en espera nunca se interrumpen.

El manejador lee los registros interrumpidos. Si el PC es código traducido, consulta el registro de bloques de `native/faults` sin bloqueos y guarda la dirección invitada del bloque. En código traducido no recorre la pila, porque x29 y x30 son registros invitados. En código nativo recorre la cadena de x29 dentro de los límites de la pila del hilo: en macOS los da pthread, y en Android, la tabla de `/proc/self/maps` que publica el escritor. Después ocupa una ranura de un anillo MPMC de 8192 entradas. Si el anillo está lleno, descarta la muestra y la cuenta.

Un hilo escritor agrega por segundo, interna las pilas y simboliza las direcciones nativas con `dladdr`. Las direcciones invitadas las nombra el hilo de la VM en cada ventana de cuadros y al terminar.

En la Mac, para que el registro de bloques cubra todo el tier 1 como en Android, Black registra todos los bloques mientras el muestreador está activo. `BLACK_PERF=1` también activa `BLACK_LOAD_STATS=1` para tener ventanas de cuadros.

El propio archivo mide el costo del perfilador: la línea `C` lleva los ciclos del manejador y la CPU del escritor. `summary.md` lo muestra en `profiler cost`. Banco de Lua en serie:

| | por muestra (manejador) | escritor | total | muestras por segundo de CPU |
|---|---|---|---|---|
| Mac M3 Pro | 0,45 µs | 34 ms | 0,54 % | 219 |
| Android (emulador) | 1,06 µs | 3,8 ms | 0,14 % | 252 |

En la Mac, seis pares intercalados medidos con `/usr/bin/time -l` dieron +0,4 % de instrucciones, y los ciclos y el tiempo quedaron dentro del ruido. La cifra no incluye la entrega de la señal por el kernel, de unos pocos µs por muestra.

## Límites

- Solo hay muestras de CPU. El tiempo esperando a la GPU, al vsync o a cerrojos aparece en las secciones de cuadros y de GPU, no en funciones.
- La tasa real depende del tick del kernel: unas 250 muestras por segundo de CPU en Android y 180–260 en macOS. Cada muestra vale una fracción del CPU medido en su ventana, así que los ms son proporcionales y no conteos fijos.
- Las funciones del juego no tienen nombre si el ejecutable no trae símbolos. Se identifican por `módulo+rva`, que es estable entre corridas del mismo binario.
- Si el proceso muere, se pierde como mucho el último segundo, y no se escribe la línea `E`.

## Formato de `black.perf`

Es texto, con un registro por línea. Las direcciones y las marcas de tiempo van en hexadecimal.

```text
black-perf 1 hz= pid= freq= start= base= os= exe_size= exe=
S id tid gtid kind guest pc lr frames...       # pila internada; kind 0 nativo, 1 tier 1, 2 tier 2
W start end user_us sys_us samples dropped id:n ...
C now handler_ticks= writer_us=
N pc módulo+desplazamiento símbolo
G ip sitio función
T tid nombre
E now samples= dropped= stacks=
```
