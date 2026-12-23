# Black

Traductor experimental para ejecutar programas Windows x86-64 directamente en Android ARM64. El cargador PE, el generador de instrucciones AArch64, el despachador y las funciones de Windows están en este repositorio. [iced-x86](https://github.com/icedland/iced) decodifica instrucciones y muestra diagnósticos. Black genera y ejecuta el código ARM64. Usa libc para las páginas nativas y el reloj. En Android hay soporte inicial para traducir Direct3D 11 y 12 a Vulkan. Black funciona sin ejecutar Wine, Proton, FEX, DXVK ni VKD3D. Para [teselación DXIL](native/tessellation/README.md) enlaza una selección de dxil-spirv de forma estática. Su compilación requiere CMake 3.24 o posterior, Ninja y Python 3.

[Pruebas en Apple Silicon](docs/mac.md) · [Compilación para Android](android/README.md) · [Partidas guardadas](docs/saves.md) · [Interruptores](docs/switches.md) · [Inventario de compatibilidad](docs/inventory/README.md) · [Licencia MIT](LICENSE)

## Compatibilidad general

La unidad de trabajo es una función de Windows, una familia de instrucciones o una operación gráfica que puedan usar distintos programas PE32+. El objetivo de rendimiento se mide por carga y se contrasta con el resultado del programa.

| Componente | Ruta de ejecución | Comprobación |
| --- | --- | --- |
| CPU | El generador de Black emite bloques ARM64 a partir de instrucciones x86-64. | Comparación de registros, memoria, excepciones y datos de prueba de FEX. |
| Windows | El cargador vincula las importaciones con el código de Black compilado para ARM64. | Programas x64 pequeños verifican punteros, resultados, errores y llamadas de vuelta al invitado. |
| Gráficos | Black convierte Direct3D a Vulkan y los shaders admitidos a SPIR-V. | Validación de SPIR-V, lectura de píxeles y comparación de resultados de cómputo. |

Black reparte bucles x64 de cálculo independiente entre varios núcleos ARM64. Admite bucles de un bloque que operan con registros o leen memoria compartida. Si un hilo sale anticipadamente o provoca una excepción, Black descarta las copias de los registros y vuelve a ejecutar ese tramo por turnos. Las escrituras y las llamadas de Windows siguen en el planificador cooperativo. Para verificar el resultado y medir el uso simultáneo de CPU con uno, dos y cuatro trabajadores, ejecutá `tools/check-thread-scaling --require-parallel` en una Mac ARM64 con al menos cuatro núcleos. La [guía de pruebas de Mac](docs/mac.md) registra los resultados y el alcance de cada operación. Las [pruebas históricas en la Legion](docs/legion.md) se conservan para detectar regresiones.

En la compilación de laboratorio con `tools/check-staged --legion-apk`, [check-android-runtime](tools/check-android-runtime) revisa la arquitectura y las dependencias ELF directas. Los programas de ejemplo dentro de los recursos del APK son entradas x64 para el traductor. La inspección de ELF no detecta cargas dinámicas posteriores ni identifica la procedencia del código enlazado estáticamente.

## Uso

Usar únicamente programas propios o de confianza. El JIT ejecuta código nativo en el proceso de prueba. Los controles de límites son experimentales y no ofrecen aislamiento de seguridad.

Para el host se necesita ARM64 con Rust estable y Cargo. Los ejemplos se compilan con MinGW-w64. En Android se necesita un dispositivo ARM64 conectado por ADB, la variable `ANDROID_HOME` con el NDK 27.3.13750724 o `ANDROID_NDK_HOME` para elegir otro NDK.

```sh
cargo test --locked --release
tools/build-probe
tools/check-dll
tools/check-windows
tools/check-paths
tools/check-stdio
tools/check-mapping
tools/check-startup
tools/check-shaders
tools/check-user32
tools/check-display
tools/check-memory
tools/check-registry
tools/check-winrt
tools/check-lab
cargo run --locked --release -- target/frame.exe
rustup target add aarch64-linux-android
tools/android-unit "$SERIAL"
tools/android-probes "$SERIAL"
tools/android-probes "$SERIAL" --reuse-pe wait11 blend11 blend12 registry
tools/check-heavy "$SERIAL"
```

El [manifiesto de pruebas](tools/probe-suite.py) reúne los programas x64, sus resultados esperados y los errores que deben producir las entradas inválidas. Ambos sistemas comprueban los valores exactos. `tools/mac-probes --list` muestra los casos. El ejecutor de Android crea un directorio temporal propio y lo retira al salir. No instala un APK ni toca los datos de DroidDeck.

La prueba de presentación de Direct3D 12 con `BLACK_OFFSCREEN=1` usa imágenes locales de Vulkan sin enviar cuadros a Android. Incluye dos o tres búferes, las consultas de color SDR de IDXGISwapChain4 y las vistas 2D y de un solo elemento de un arreglo. Cada variante debe devolver `0xd1200708` tras 1.800 presentaciones sin entrada. Para destinos de presentación BGRA8 se conservan los canales lógicos de color de la superficie RGBA de Android y se rechazan las copias de bytes de esos destinos.

`tools/check-heavy` ejecuta siete veces una DLL de prueba a una dirección virtual alta. Verifica las instrucciones ejecutadas y el hash antes de informar las medianas de tiempo y mapeos del traductor. Sin número de serie usa el anfitrión ARM64.

Para estudiar los arranques, guardar copias locales de los ejecutables en `.local/`. El repositorio excluye esos archivos.

```sh
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" .local/castle.exe .local/hades.exe .local/ghost.exe
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" --compare .local/castle.exe .local/hades.exe
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" --compare-stores .local/ghost.exe
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" --compare-pages .local/ghost.exe .local/castle.exe .local/hades.exe
```

La ejecución normal tiene un límite de 500 millones de bloques. Se puede cambiar con `BLACK_MAX_BLOCKS`. El programa devuelve 0 al retornar del programa, 1 al encontrar una operación pendiente y 2 ante errores de entrada. En comparación, 0 indica coincidencia entre las variantes incluso cuando ambas se detienen en el mismo punto. La comparación se corta al crear el primer hilo secundario. `BLACK_LOG=1` en el host registra las llamadas al sistema. `BLACK_LOG=recent` solo conserva los identificadores de las últimas 32 llamadas para el diagnóstico al salir. `BLACK_TRACE=1` también muestra los primeros bloques y desactiva el enlace entre ellos. Los registros pueden contener datos privados.

## Cobertura estática

`tools/check-imports` comprueba por separado la tabla de importaciones y las cargas diferidas con la CRT predeterminada y con `BLACK_NATIVE_CRT=0`. Pasale el ejecutable primero y todas las DLL locales de la aplicación. Para comprobar nombres construidos en memoria, usá una traza privada de `BLACK_LOG=1` o el registro de importaciones fallidas y marcá las exportaciones necesarias con `--require`.

```sh
tools/check-imports --static-only --trace .local/cycles/arranque.log \
    --require 'msvcrt.dll!vsprintf' .local/app/programa.exe .local/app/*.dll
```

Las consultas observadas en `GetProcAddress` pueden ser opcionales. Se informan en `lookup` y solo son obligatorias si se indican con `--require`. Sin `--static-only`, se buscan también referencias literales con los archivos de Wine en `.local/ref/wine`. Una referencia `possible` puede ser solo una cadena. Las filas `session` requieren una sesión conectada y `sdk-fallback` identifica la respuesta de Black cuando falta el proveedor. La auditoría no ejecuta código invitado.

`tools/check-coverage archivo.exe motor.dll` mide la emisión AArch64 para instrucciones individuales de funciones x64 con tablas de excepciones. Usa los módulos en disco sin ejecutarlos. Descarta rangos no ejecutables, solapados o con errores de decodificación, y omite NOP e INT3. Los huecos incluyen instrucciones que el despachador ejecuta fuera del emisor. El análisis omite código generado durante el arranque, funciones sin metadatos y dependencias que no se le indiquen.

La cuenta de nombres de API busca cadenas literales en los fuentes para orientar el trabajo. Puede incluir un símbolo con otra DLL o con argumentos que todavía no se admiten. El porcentaje de instrucciones aceptadas no permite inferir la proporción de trabajo restante ni validar la corrección del código emitido.

En [Apple Silicon](docs/mac.md) también se pueden comprobar programas DXBC integrados en archivos locales y dibujar un patrón de referencia con las parejas de shaders compatibles. Con `tools/check-engine .local` se pueden cargar las bibliotecas Windows de Unity desde una instalación propia y probar el asignador de memoria de IL2CPP.

## Alcance

- Carga la imagen PE32+ en su dirección preferida, inicializa TLS e identifica las importaciones. Las direcciones de importación se resuelven en Black al invocar cada función. Con un directorio montado, las rutas de módulos, el directorio inicial y los argumentos reflejan la ubicación relativa de la instalación en `C:\`. Sin montaje se usa `C:\game.exe`. Se admiten DLL locales con importaciones estáticas y dinámicas, reubicaciones de 64 bits, TLS y callbacks de inicialización. Los directorios de usuario, las redirecciones y los archivos de registro del juego existen en memoria y se descartan al salir. Si Steam inicia el proceso, el registro virtual permite descubrir el cliente activo.
- Traduce un subconjunto de enteros, saltos, atomics y SIMD. Las páginas JIT contienen varios bloques y alternan entre escritura y ejecución mientras el hilo está en el despachador. La última referencia libera la página. Los destinos de los saltos enlazados se verifican contra la dirección invitada completa. Una escritura que podría afectar código obliga a salir y revalidar los bytes.
- El modo AVX experimental habilita una CPU virtual con AVX y F16C parciales y guardado de x87, SSE e YMM en el formato estándar de XSAVE. Siguen pendientes instrucciones, casos de redondeo y excepciones. Las [pruebas en Apple Silicon](docs/mac.md#rondas-de-cpu-windows-y-gráficos) detallan los límites de precisión de x87 y 3DNow!.
- El cargador resuelve reenvíos de exportaciones por nombre y ordinal. Los servicios de Windows incluyen temporizadores con APC y entrega de algunas excepciones a manejadores vectorizados x64. Hay límites de memoria, sincronización y carga de DLL. La pantalla virtual mide 1920 × 1080 a 96 DPI. La versión virtual es Windows 10, compilación 19045, con región en-US. La integración opcional con el cliente Steam de DroidDeck se describe abajo.
- DirectInput 8, XInput e HID comparten el estado de los mandos. La captura en bucle de WASAPI lee la mezcla de salida de Black, incluidos los flujos de WinMM, sin acceso al micrófono. Se verificaron muestras de audio y mandos inyectados en la Mac. Queda por validar la salida física en Android.
- Black ejecuta procesos PE secundarios desde el montaje invitado y permite compartir eventos y semáforos por herencia. La resolución de programas no invoca un intérprete de comandos del anfitrión.
- XAudio2 2.8 y 2.9 mezcla voces PCM y DirectSound admite buffers 3D. Media Foundation lee audio WAV y vídeo AVI sin compresión. DirectShow permite pausar y buscar cuadros en ese formato.
- Las [pruebas de Win64 en ARM64](docs/mac.md#validación-del-inventario-en-arm64) cubren copias Vulkan, dibujo básico WGL mediante CGL en Mac, superficies DirectDraw y triángulos Direct3D 9 en CPU. El [mapa de parches de Proton](docs/inventory/proton-review.tsv) especifica la cobertura y las comprobaciones pendientes.
- La traducción parcial de DXIL a SPIR-V incluye lecturas de texturas enteras y acceso a descriptores desde la etapa de vértices. El [inventario](docs/inventory/README.md) distingue los módulos admitidos en el perfil normal y en el experimental.
- Cada hilo invitado tiene pila, registros, TEB, TLS y último error independientes. Black admite hasta ocho trabajadores simultáneos en los bucles compatibles. Las esperas con plazo, los temporizadores activos, las trazas y el perfilado mantienen el orden cooperativo. Usá `BLACK_PARALLEL=0` con la CLI para repetir una prueba en serie. La prioridad solicitada se registra sin modificar el sistema anfitrión.
- Direct3D 11 admite búferes, dibujo indexado, dibujo por instancias, constantes, consultas, texturas de muestreo con niveles, arreglos de texturas 2D y cubos de seis caras, copias entre imágenes en la GPU y acceso de CPU con Map y Unmap. Black traduce un subconjunto de DXBC a SPIR-V. El cómputo de Shader Model 5.0 admite texturas RGBA8 de dos y tres dimensiones, constantes, muestreo explícito y memoria compartida del grupo. La [prueba de cálculo](docs/mac.md#cómputo-de-direct3d-11) comprueba la salida desde un ejecutable x64. Los formatos BC dependen del dispositivo Vulkan.
- Direct3D 12 admite parte de las listas de comandos, barreras, descriptores y sincronización con fences. Hay transferencias entre búferes DEFAULT, UPLOAD y READBACK. El dibujo admite atributos por instancia con paso uno y puede leer vértices e índices R16/R32 de memoria local de la GPU cuando se conoce el rango de índices subido. Se prueban imágenes auxiliares de color con vistas RTV, SRV y UAV, dibujo a un destino RGBA8 o BGRA8 UNORM por vez, borrado y copias. El [muestreo de texturas 2D y las constantes](docs/mac.md#muestreo-y-constantes-en-direct3d-12) se comprueban en el proceso local con programas x64. El [cómputo de Direct3D 12](docs/mac.md#cómputo-de-direct3d-12) permite escribir imágenes RGBA8 desde programas DXBC 5.0 y usarlas después como entrada de dibujo. También admite [borrados completos y parciales de esas imágenes](docs/mac.md#borrados-uav-de-direct3d-12) y barreras UAV globales. El [receptor externo de Direct3D 12](docs/mac.md#superficies-intermedias-entre-procesos) conserva en su GPU las texturas generadas por dibujo o cómputo entre listas y cuadros. También admite texturas cargadas por CPU, constantes y muestreadores. El juego puede [leer los resultados de la GPU](docs/mac.md#lectura-de-texturas-desde-el-juego) en búferes READBACK.
- DXGI enumera adaptadores Vulkan. La [aplicación independiente](android/README.md) presenta la textura de un programa x64 mediante un AHardwareBuffer. La variante de laboratorio procesa órdenes de Direct3D 11 y 12 de otro proceso y devuelve la entrada de XInput. En [Apple Silicon](docs/mac.md#direct3d-11-entre-procesos) se puede comprobar en dos procesos la geometría, el [cómputo con texturas 2D y 3D](docs/mac.md#cómputo-de-direct3d-11-entre-procesos), el muestreo, las [consultas de la GPU](docs/mac.md#consultas-de-gpu-en-direct3d-11) y las lecturas que solicita el código x64. Falta verificar esa ruta con un juego.

## Prueba con el cliente de Steam de DroidDeck

Esta prueba opcional requiere habilitar el control de desarrollador en DroidDeck y una instalación propia de Steam con el juego disponible. Debe ejecutarse con la sesión Steam de DroidDeck en estado `READY`, sin juegos activos. Se puede usar su modo sin conexión. La herramienta busca `tools/droiddeckctl` en el repositorio hermano DroidDeck. Se puede seleccionar otra ruta con `DROIDDECKCTL` y el paquete de la instalación existente con `DROIDDECK_PACKAGE`.

```sh
"${DROIDDECKCTL:-../DroidDeck/tools/droiddeckctl}" --serial "$SERIAL" start steam --wait --reuse
tools/steam-test "$SERIAL" 2215430 GhostOfTsushima.exe
tools/steam-test "$SERIAL" 1145350 Ship/Hades2.exe
tools/steam-test "$SERIAL" 4231820 "Castlevania Belmont's Curse.exe"
```

El último argumento es la ruta del ejecutable dentro de la carpeta que informa Steam. El ejecutor consulta la biblioteca del cliente y comprueba la instalación y la suscripción. Si hay opciones de lanzamiento personalizadas se detiene antes de modificarlas. En una instalación sin opciones, crea un directorio temporal privado, configura un único arranque de Black mediante `%command%`, solicita el lanzamiento desde Steam y restaura las opciones al detectar el inicio. Elimina los archivos temporales al terminar. Un corte de conexión o el cierre forzado del cliente durante esa ventana podría dejar una opción de prueba activa. Verificar las opciones del juego si se interrumpe el proceso. Como cualquier lanzamiento desde la biblioteca, Steam puede registrar actividad del juego.

Black se ejecuta directamente como binario Android ARM64 y comprueba que el identificador solicitado coincide con el del proceso iniciado por Steam. Usa la biblioteca ARM64 que Valve instala con el cliente para consultar la suscripción mediante [ISteamClient](https://partner.steamgames.com/doc/api/ISteamClient) e [ISteamApps](https://partner.steamgames.com/doc/api/ISteamApps). El montaje permite leer los recursos del juego y el archivo `steamclient64.dll` instalado. Las escrituras de archivos que admite Black se quedan en memoria. No extrae credenciales ni instala otra copia de Steam. La integración depende de las versiones de interfaz indicadas en `src/win/steam.rs`. Todavía faltan funciones de Steamworks. La prueba se detiene ante llamadas desconocidas.

La variable `BLACK_GAME_ARGS` pasa argumentos al proceso de Windows durante esa prueba. Por ejemplo, `BLACK_GAME_ARGS=-nolauncher` solicita el arranque directo en los juegos que ofrecen esa opción.

Para ver en qué se va la CPU, los cuadros y la GPU de una corrida, usar `tools/prof` (ver [docs/prof.md](docs/prof.md)). Para repetir un mismo cuadro de Direct3D 12 sin el juego, usar `tools/frame12` (ver [docs/frame12.md](docs/frame12.md)). `BLACK_PERF=1` cuesta menos del 1 % y el resumen informa su propio costo. Para medir las salidas del código traducido se puede anteponer `BLACK_PROFILE=1` a la prueba. El perfil añade trabajo en el despachador. Desactivarlo para medir tiempos de arranque. `BLACK_TEST_LOOP=1` permite recompilar con Enter y terminar con q. El bucle se cierra tras 90 segundos sin interacción.

`BLACK_TEST_CRT` acepta una carpeta local con DLL x64 del redistribuible de Visual C++ de la instalación propia. La herramienta transfiere las DLL conocidas al directorio temporal de la prueba. El cargador da prioridad a los archivos del juego y traduce las bibliotecas como código invitado. Los binarios comerciales se mantienen fuera del repositorio.

`BLACK_EXPERIMENTAL_D3D12=1` permite probar solicitudes 12.0 si Vulkan cumple los requisitos físicos mínimos de Black. En esa ruta se negocian las opciones básicas de recursos y descriptores. La consulta de niveles mantiene 11.0 como máximo. El perfil experimental también acepta solicitudes de Shader Model hasta 6.6 para probar la ruta de DXIL. La compatibilidad es parcial. Solo se traducen los programas de vértices y píxeles con operaciones, firmas y flujo de control admitidos por el [lector de DXIL](probes/dxil/README.md). Las operaciones desconocidas detienen la prueba. El perfil ordinario sigue rechazando esa consulta.

## Iteración en paralelo

En Apple Silicon, `tools/mac-probes blend11 blend12 volume11-srgb cube11 threads modules` compila programas de Windows y verifica sus resultados en el traductor. Para la ruta gráfica de dos procesos se usan `tools/check-display11` y `tools/check-display12`. La [prueba de Unity](docs/mac.md#proyecto-de-unity-para-windows) permite investigar el motor con un proyecto propio. Los controles de estas pruebas son simulados.

Para ejecutar los juegos instalados en la Legion con una sola compilación de Black, seleccionar el paquete de DroidDeck y, si se necesitan, las DLL del redistribuible como en la prueba individual.

```sh
BLACK_MAX_BLOCKS=1200000000 tools/legion-cycle "$SERIAL" ghost hades castle
tools/check-pipeline12 .local/cycles/REGISTRO.log
```

El primer comando admite cualquier subconjunto de los tres nombres. Ejecuta en serie, sin instalar APK y con renderizado fuera de pantalla. Arranca Steam si DroidDeck está inactivo, usa `-nolauncher` en Ghost y comprueba la restauración de las opciones después de cada arranque. Coordinar el uso exclusivo antes de empezar. El directorio temporal de bloqueo se crea después de compilar. Otra sesión que quiera usar la tablet debe respetar el mismo bloqueo. El código de salida 1 indica una parada del programa invitado y 2 un fallo del ciclo. El registro local separa el tiempo del lanzamiento y el tiempo dentro de Black. Con `BLACK_GUEST_DEBUG=1` se incluyen hasta doce mensajes recientes del programa, que pueden contener datos privados.

Cada ejecución individual tiene un presupuesto de 500 millones de bloques por defecto. El ejemplo lo amplía a 1.200 millones para cubrir el arranque de Unity. El límite de tiempo independiente es de 40 segundos para Black. El registro mide la compilación una vez y el tiempo hasta que Steam vuelve a estar disponible antes de cada prueba. Por juego, `total_ms` incluye el lanzamiento, la ejecución y la limpieza. `black_ms` procede del traductor y `launcher_ms` es la diferencia. `cycle_ms` incluye también las esperas de Steam entre juegos. Si falla una compilación gráfica, el resumen conserva el último rechazo además del motivo de parada. Comparar los tiempos de ejecución solo para cargas y puntos de parada equivalentes.

El segundo comando reproduce en la Mac la validación de los estados fijos de Direct3D 12 rechazados durante una prueba. Usa el mismo código Rust que el traductor, agrupa estados idénticos y enumera los campos pendientes. Requiere un registro con líneas `compat pso12-v1`. Un resultado aceptado cubre el estado fijo. La compilación de shaders, la ejecución en la GPU y la entrada se verifican por separado. Con el diagnóstico activado, un rechazo en el shader de vértices permite detectar también el primer error del shader de píxeles en el mismo lanzamiento. En fallos de lectura o escritura, el resumen conserva el módulo y el desplazamiento si se conocen. El registro privado identifica el hilo de cada llamada reciente.

### Compilar para probar un cambio

`tools/android-fast` hace la compilación rápida para Android y escribe en la última línea de la salida estándar la ruta del binario sin símbolos, `target/lab/aarch64-linux-android/iterate/black-stripped`. Incluye lo mismo que `BLACK_TEST_DISPLAY=1 tools/android-build`, con el perfil `iterate`: incremental y sin optimizar entre unidades. Usarlo para comprobar arreglos. Para medir FPS y para publicar, usar la compilación de siempre, que deja su binario en `release`.

El primer uso en un worktree toma las dependencias ya compiladas de otro, sin ocupar disco de más. `BLACK_BUILD_SEED=0` lo evita. `tools/build-tessellation` guarda el compilador de shaders de Android en `~/.cache/black`, según el contenido de sus fuentes, y lo comparte entre worktrees. `BLACK_CACHE_DIR` cambia el lugar, y vacío lo desactiva.

Mientras la tablet está ocupada, `tools/android-build --lint` ejecuta Clippy con el NDK del proyecto y `tools/android-build --tests --no-run` prepara los binarios de prueba sin acceder al dispositivo. Ejecutar `tools/android-unit "$SERIAL"` una vez reservado. Para probar el coordinador sin dispositivo, ejecutar `python3 -m unittest discover -s tools/tests`.

## Inventario de compatibilidad

El [inventario de FEX, Wine y Proton](docs/inventory/README.md) reúne prioridades, resultados y pasos de reproducción. El [paquete sin conexión](docs/inventory/black-inventory.zip) incluye un buscador y las tablas completas.

## Licencia y contribuciones

El código propio de Black se distribuye bajo la [licencia MIT](LICENSE). Las dependencias y los materiales de terceros conservan sus licencias. La [selección de dxil-spirv](native/tessellation/README.md) incluye los [avisos originales](native/tessellation/licenses/). El [decodificador BC](native/bcdec.h) conserva su [licencia MIT](native/tessellation/licenses/bcdec.MIT). El inventario identifica las revisiones de FEX, Wine y Proton usadas para comparar comportamientos.

Para proponer una mejora, acompañá el cambio con una prueba reproducible y el resultado esperado. Si afecta al rendimiento, incluí la carga de trabajo, la plataforma y una medición de referencia. Mantené las credenciales, trazas, ejecutables comerciales y archivos de juegos fuera de Git. Las pruebas propias pueden usar `.local/` para los datos privados.

Las referencias cortas a commits en las mediciones previas a la publicación identifican compilaciones históricas. El historial público empieza con la primera versión de código abierto.
