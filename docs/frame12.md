# Grabar y repetir un cuadro de Direct3D 12

`tools/frame12` graba un cuadro de un programa D3D12 y lo repite sin el programa: sin Steam, sin carga y sin el juego. Sirve para probar un cambio de Black sobre el mismo cuadro en segundos y con la misma imagen de referencia.

## Nivel de la grabación

Se graban las llamadas de la API D3D12 desde el código x64 invitado. `frame12.dll` se carga al crear el dispositivo y sustituye las entradas de las tablas COM que Black entrega al programa. `repeat.exe`, también x64, crea los mismos objetos y hace las mismas llamadas desde los mismos hilos.

Por qué ahí y no en otro nivel:

- La repetición recorre toda la capa D3D12 de Black: llamadas importadas, rutas rápidas, candado global, descriptores, barreras, envíos y GPU. Una captura de Vulkan se saltaría esa capa, que es donde está buena parte del tiempo de CPU.
- Grabar dentro de Black fijaría su representación interna, y es justo lo que cambia entre dos versiones que se quieren comparar. La API no cambia, así que una grabación sirve para cualquier compilación.
- No se toca ninguna ruta frecuente. Sin `BLACK_FRAME12`, lo único nuevo es una comparación de nombre en el camino general de las llamadas importadas.

## Uso en la Mac

```sh
tools/frame12 build                                        # frame12.dll y repeat.exe
tools/frame12 record .local/frame12/prueba target/present12.exe --at 60
tools/frame12 image .local/frame12/prueba                  # image.png con la imagen original
tools/frame12 repeat .local/frame12/prueba exact=2 loops=60 flights=2
tools/frame12 check target/*12.exe --at all                # graba y repite varios programas
```

`BLACK=RUTA` elige el binario. Para comparar dos versiones se repite la misma grabación con cada una, alternándolas.

Opciones de la repetición:

| Opción | Valor inicial | Efecto |
|---|---|---|
| `exact=N` | 2 | Repeticiones iniciales que restauran la memoria y comparan la imagen píxel a píxel |
| `loops=N` | 60 | Repeticiones medidas |
| `flights=N` | 1 | Cuadros en vuelo, de 1 a 3 |
| `serial=1` | 0 | Un solo hilo hace todas las llamadas en el orden grabado |
| `addresses=0` | 1 | No intenta dar a los búferes su dirección original |

El código de salida es 0 si la imagen coincide, 1 si difiere, 2 si falta algo para empezar, 3 si falla la creación de un objeto, 4 si falla una llamada y 5 si no había nada que comparar. Si la imagen difiere, la repetida queda en `again.bin` y se ve con `tools/frame12 image DIR --again`.

## Qué significan los tiempos

`repeat: median_ms` da la mediana por cuadro:

- `wall`: desde que arrancan los hilos hasta que terminan sus llamadas.
- `busy`: suma de todos los hilos sin las esperas entre ellos. **Incluye el tiempo parado en el candado global**, por eso no es tiempo de CPU. Para separarlos, añadir `BLACK_PERF=1` o las mismas variables de diagnóstico que con el juego.
- `wait`: suma de las esperas a otro hilo o a un fence.
- `execute` y `present`: la parte de `busy` dentro de `ExecuteCommandLists` y de la presentación.
- `gpu`: entre dos marcas de tiempo que rodean el cuadro. Incluye los huecos entre envíos y, con varios cuadros en vuelo, lo que se solape con el anterior.
- `rewind`: devolver las texturas a su estado inicial. Es trabajo de la herramienta, no del cuadro.
- `whole`: el ciclo completo con `rewind` y, si `flights=1`, la espera de la GPU.

`frame_ms` es la duración media del ciclo. `repeat: thread N` reparte `busy` y `wait` del último cuadro por hilo.

La Mac comprueba que la repetición es fiel. Los tiempos que cuentan son los de la tablet.

## Comprobar la imagen

La comparación píxel a píxel solo vale en la GPU donde se grabó. Dos GPU no rasterizan igual y la repetición lo refleja. Con `threads12`, cuatro hilos y 640×360:

| Imágenes comparadas | Píxeles distintos |
|---|---|
| Repetición y grabación, en la misma GPU (Mac o emulador) | 0 |
| El programa en el emulador y en la Mac | 18.995 |
| Grabado en el emulador y repetido en la Mac, contra el programa en la Mac | 411 |

Los 411 vienen de una textura que el cuadro hereda del anterior y que se grabó en la otra GPU.

## Límites

- Entre dos llamadas no está el trabajo propio del juego. Los hilos llegan antes al candado global y compiten más que en la partida. `frame_ms` no predice los FPS del juego: sirve para comparar dos versiones de Black.
- Cada método se llama desde un único sitio del repetidor. Un cambio que dependa de la cantidad de sitios de llamada, como la tabla de rutas rápidas, se ve mejor que en el juego.
- Una consulta de un fence que el juego sondeaba se convierte en una espera.
- Se repiten también las escrituras de descriptores hechas desde que empezó la primera lista que usa el cuadro.
- No se guarda el contenido de las texturas MSAA. En una memoria compartida por varias texturas, solo la última activada conserva el suyo.
- No se graban recursos por teselas, stream output, `WriteToSubresource` ni las barreras con disposición de `ID3D12GraphicsCommandList7`.
- Si un búfer no recupera su dirección y el cuadro guarda direcciones en memoria, el repetidor lo avisa.

Las líneas `resources without contents`, `lists without their start` y `calls not recorded` dicen cuánto le falta a una grabación. En una completa valen cero.

## Archivos

Una grabación es un directorio. Contiene datos del juego, así que va en `.local/` y nunca a Git.

| Archivo | Contenido |
|---|---|
| `frame.bin` | Descriptores, objetos, índice de contenidos y, al final, la cabecera. Sin cabecera, la grabación no terminó |
| `events.bin` | Las llamadas en orden, con su hilo |
| `data.bin` | Memoria y texturas al empezar el cuadro, lo que el programa escribe durante el cuadro y la imagen final |
| `blobs.bin` | Shaders y firmas de raíz |
| `report.bin` | Mensajes del grabador |

`frame12/format.h` define las estructuras.

Una grabación tiene tres pasos. Al dispararla se guardan los descriptores y empiezan a grabarse las listas. Dos presentaciones después se vacía la GPU y se copia la memoria. En la presentación siguiente se copia la imagen y se cierra. El segundo paso detiene el juego lo que tarde en escribir toda su memoria de GPU.

Se dispara con `BLACK_FRAME12_AT=N` en la presentación N, o al crear el archivo `go` dentro del directorio. `BLACK_FRAME12_AT=all` graba desde el principio programas sin ventana: cada lectura de un búfer READBACK queda como comprobación.

## Grabar un cuadro de un juego en la tablet

Lo hace quien tenga el turno del dispositivo. Ejemplo con el mundo de Ghost of Tsushima:

1. Partir de una rama que incluya esta herramienta y lanzar el juego como siempre, con una variable más:

   ```sh
   BLACK_TEST_FRAME12=ghost-mundo tools/steam-test "$SERIAL" 2215430 GhostOfTsushima.exe
   ```

   La variable se suma a las que ya use la prueba. `BLACK_TEST_SECONDS` tiene que cubrir la carga, llegar al mundo y unos minutos más: `steam-test` cierra el juego al cumplirse, y sin esa variable son 40 s. El juego corre con las tablas COM sustituidas, así que esa corrida no sirve para medir FPS. La carpeta `ghost-mundo` se vacía al lanzar.

2. Cargar la partida, esperar a que el mundo esté quieto y comprobarlo con una captura.

3. Desde otra terminal, sin cerrar el juego:

   ```sh
   tools/frame12 go "$SERIAL" ghost-mundo
   ```

   Termina con `frame12: complete, with its image`. El juego se detiene mientras copia su memoria y luego sigue. Hace falta en la tablet tanto espacio libre como memoria de GPU use el juego.

4. Traerla y comprobarla en la Mac:

   ```sh
   tools/frame12 pull "$SERIAL" ghost-mundo
   tools/frame12 image .local/frame12/ghost-mundo
   tools/frame12 repeat .local/frame12/ghost-mundo exact=1 loops=0
   tools/frame12 image .local/frame12/ghost-mundo --again
   ```

   `pull` va en partes de 1 GB. Si se corta, repetir la orden y sigue donde quedó.

   `image.png` tiene que ser la escena de la captura del paso 2. `again.png` tiene que mostrar lo mismo a simple vista, aunque la repetición informe `image differs` porque la GPU es otra. La Mac puede no admitir algún formato del juego. La comprobación estricta es la del paso 5.

5. Cerrar el juego y repetir en la tablet:

   ```sh
   tools/frame12 tablet "$SERIAL" .local/frame12/ghost-mundo exact=2 loops=60 flights=1
   ```

   La primera vez copia la grabación a `/data/local/tmp/black-frame12/`. Las siguientes solo copian el binario. `--cli RUTA` usa otra compilación de `tools/android-build` y las variables `BLACK_*` del entorno pasan a la prueba. Requiere el mismo turno que cualquier prueba física.

6. Borrar la copia de la carpeta del juego con `tools/frame12 drop "$SERIAL" ghost-mundo`, y la de la prueba, cuando ya no se use, con `tools/frame12 tablet "$SERIAL" .local/frame12/ghost-mundo --forget`.

El proceso de la repetición no es el del juego: `cpuset=` dice en qué núcleos puede correr. Comparar siempre repeticiones con repeticiones.

## Comprobado

El 22 de diciembre de 2026, en una Mac M3 Pro y en el emulador de Android:

- Dibujo, presentación, texturas y `threads12` (tres hilos auxiliares, anillos de constantes y descriptores, dos cuadros en vuelo): 0 píxeles distintos, también después de 60 repeticiones. Una textura estropeada a propósito da 10.741.
- Una grabación de la Mac se repite en Android sin píxeles distintos en `present12`. `threads12`, grabado en Android con `go`, se repite allí sin diferencias.
- Tamaño: 5,4 GB y 3.110 objetos se graban en unos 9 s y se cargan en 3 s, con la misma imagen y cada búfer en su dirección. También con 40 GB de direcciones liberadas antes.
- Pruebas de vkd3d-proton en modo `all`: de 207 que dejan algo que comparar, 201 coinciden. Dos miden tiempo, dos agotan la memoria porque ese modo no libera recursos y dos de esfuerzo superan los 5 s de espera de la GPU. El resultado de las 596 no cambia al cargar la biblioteca.
- Sondas del repositorio en modo `all`: 256 coinciden. Cinco difieren porque su resultado cambia en cada ejecución: dos consultas de tiempo y tres `ssbo12`. Dos usan teselas.
- Apagado: 654,2 millones de instrucciones en `threads12`, contra 655,7 sin la herramienta (mediana de 16 pares).

`pull`, `go` y `drop` se probaron con un sustituto local del canal de la tablet. Falta una grabación en la tablet.
