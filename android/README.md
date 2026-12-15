# DroidDeck Black

Ejecutar `android/build` en la raíz de Black. Usa el SDK 36, Build Tools 36.0.0, NDK 27.3.13750724, JDK 17, Rust con el destino `aarch64-linux-android` y el compilador `x86_64-w64-mingw32-gcc`. El APK de desarrollo queda en `target/display/Black.apk` y utiliza una clave local de prueba en `.local/black-display.keystore`. El paquete `com.danielg.droiddeck.black` requiere Android 12 o posterior y ARM64. No solicita permisos.

## Prueba independiente

Instalar solo ese APK, abrir DroidDeck Black y elegir **Probar pantalla y mando** mediante A, Enter o toque. El servicio privado `:pattern` dibuja cuatro franjas de color y un cuadrado blanco en movimiento. El eje vertical del stick izquierdo mueve el cuadrado y un botón lo vuelve negro.

El resultado esperado es de 900 cuadros y 899 liberaciones. La cantidad de descriptores de sincronización puede variar si el compositor ya terminó de leer un cuadro. El diagnóstico muestra los FPS del patrón y el estado del mando. También está en las etiquetas `BlackPattern` y `BlackScreen`. Esta medición no representa los FPS de un juego.

En la Legion con Adreno 840 se verificó el patrón visible en pantalla, 900 cuadros a 165 FPS y 899 liberaciones con señal. La prueba incluía tres búferes de 960 × 540 y un envío por cuadro con espera de confirmación. Los FPS excluyen la preparación de EGL y los búferes. No había mando conectado, por lo que falta validar la entrada física. La aplicación mantiene encendida la pantalla durante una sesión de presentación y respeta el temporizador de Android en la espera.

La compilación genera también `target/display/black-pattern`, un ejecutable para otro proceso de prueba. Lee `BLACK_PRESENT_UID` y admite la cantidad de cuadros como argumento. Android puede impedir las conexiones entre UID distintos. La Legion denegó `connectto` al proceso de shell y al proceso de Steam en DroidDeck. La prueba integrada usa dos procesos del propio paquete.

## Triángulo interactivo de Direct3D 11

**Mover triángulo x64 de Direct3D 11** ejecuta el PE de `probes/triangle.c` con `BLACK_INTERACTIVE`. El programa crea una cadena DXGI de tres búferes RGBA8 de 960 × 540, dibuja con sombreadores DXBC traducidos a SPIR-V por Black y llama a `Present(1, 0)` 1.800 veces. Vulkan escribe directamente en los búferes de Android. La presentación no lee píxeles en la CPU.

- **Mantener pulsado para A.** Cada presentación espera la confirmación de ese mismo cuadro.
- **Tocar para B.** La aplicación puede adelantar un cuadro. Espera la confirmación del anterior, importa la señal de liberación antes de reutilizar cada búfer y recoge la última confirmación al terminar. La entrada puede llegar un cuadro más tarde.

Cuando aparezca el triángulo, arrastrar un dedo desde el centro hacia una esquina. La posición controla el stick izquierdo y el contacto mantiene pulsado A, que intercambia el rojo y el azul. Al soltar, se restablece el estado del mando físico. Ambos caminos llegan al PE a través de `XInputGetState(0)`. La prueba admite un solo mando lógico. El retorno debe ser `0x70708` si se detectaron conexión, A y movimiento. Los 16 bits bajos indican los cuadros (`0x708`). Se suman `0x10000` por conexión, `0x20000` por A y `0x40000` si algún eje izquierdo superó 4.096 en valor absoluto.

Para comparar, alternar A y B en las mismas condiciones de temperatura, frecuencia y ventanas superpuestas. El modo elegido solo se aplica a esa ejecución. La prueba consulta la frecuencia de Android sin modificarla.

- `BlackJIT` muestra el resultado x64, las instrucciones y las llamadas. Los FPS se miden entre la primera y la última confirmación, sin contar el arranque.
- `BlackSwap` separa los microsegundos medios por cuadro de ejecución del invitado y grabación (`record_us`), envío a Vulkan y exportación de la señal (`submit_us`), envío al presentador (`send_us`), espera de confirmación (`feedback_us`) y espera restante de la GPU (`gpu_wait_us`). Estas esperas miden tiempo en la CPU.
- `BlackScreen` registra la frecuencia anunciada por Android y las marcas de tiempo de aceptación de cuadros por SurfaceFlinger. Sus percentiles p50 y p95 redondean los intervalos hacia arriba en pasos de 0,25 ms. El último grupo (`last_bucket`) reúne intervalos mayores de 31,75 ms. La aceptación de un cuadro no mide la latencia hasta que se ilumina el panel.

En la Legion con Adreno 840, antes de añadir la selección A/B, dos ejecuciones del modo secuencial devolvieron `0x70708` con entrada táctil, 84.001 instrucciones y 10.825 llamadas. La primera dio 75,0 FPS y la segunda, con la ventana flotante de Steam cerrada, 104,2 FPS. Estas pasadas tuvieron condiciones distintas. Falta verificar un mando físico y la carga de un juego completo.

La variante de consola, sin `BLACK_INTERACTIVE`, comprueba 24.576 píxeles en dos dibujos y devuelve `0x6000`. En la Legion la ejecución completa tomó 28.978 µs, incluidas la inicialización y la lectura de ambas imágenes. `tools/check-shaders` comprueba el código SPIR-V generado. El traductor cubre un subconjunto de DXBC.

## Prueba x64 de Direct3D 12

**Ejecutar prueba x64 de Direct3D 12** carga el PE de Windows que se compila desde `probes/clear12.c`. El servicio privado carga la biblioteca JNI de Black y ejecuta el mismo motor que la CLI. El diagnóstico espera `0x3c3f` después de verificar 15.423 píxeles en tres pasadas sobre una textura RGBA8 de 97 × 53.

El dispositivo Vulkan importa un `AHardwareBuffer` como memoria de la textura. Las lecturas que solicita el PE verifican los píxeles. Para mostrar la última pasada, Black entrega ese mismo búfer al compositor mediante una barrera de transferencia de propiedad y un semáforo Vulkan exportado como `sync_fd`. No se vuelve a leer la imagen en la CPU. El patrón oscuro se mantiene seis segundos en pantalla antes de mostrar el resultado, que también se registra con la etiqueta `BlackJIT`. Esta ruta entrega una imagen final por ejecución. No implementa una cadena de presentación continua.

En la Legion con Adreno 840 se observó la textura de 97 × 53 en pantalla. El PE devolvió `0x3c3f` tras ejecutar 250.363 instrucciones traducidas y realizar 60 llamadas de API.

## Productor

Compilar `native/presenter.c` con el NDK y enlazar `libandroid`. Usar el UID de la instalación de Black obtenido por el lanzador de confianza. El canal local comprueba los UID con `SO_PEERCRED`. La lista permitida incluye el propio UID, el usuario shell y los UID de `com.danielg.droiddeck` y `com.droiddeck.launcher`. La autenticación identifica al UID, no distingue entre procesos del mismo UID.

1. Abrir `black_present_open(uid)`. Registrar una vez dos o tres `AHardwareBuffer` RGBA8 del mismo tamaño, con una capa y uso `GPU_SAMPLED_IMAGE | COMPOSER_OVERLAY` además del uso de renderizado. Usar un búfer distinto por índice.
2. Tras grabar el cuadro, `black_present_submit` envía el índice y un descriptor de sincronización de Android. El productor conserva la propiedad del descriptor. Pasar `-1` solo si la escritura ha terminado.
3. `black_present_wait` devuelve el índice presentado, el índice anterior y el estado de conexión y una instantánea del mando con bits XInput. Antes de volver a escribir en el índice anterior, esperar su `release_fd` y cerrarlo o importarlo como semáforo de la GPU. El valor `-1` indica que la lectura terminó.
4. Cerrar con `black_present_close`. Si se pierde la superficie, descartar la sesión y sus búferes. Abrir una sesión con búferes nuevos cuando la pantalla vuelva a estar disponible.

La prueba de pantalla y mando escribe directamente en los búferes con OpenGL ES. La API del productor y el presentador no dependen de OpenGL ES. El compositor recibe el mismo búfer sin lectura de píxeles por la CPU.

## Prueba entre procesos de aplicaciones distintas

La variante opcional `android/build --lab` genera `target/display-lab/Black.apk`. Usa el mismo identificador de DroidDeck Black. Esta variante añade el permiso INTERNET para TCP local y un proveedor que admite solicitudes del UID de la consola de Android. El APK ordinario omite ambos.

Instalar la variante, mantenerla en primer plano y ejecutar `tools/lab-test "$SERIAL"` con el control de desarrollador disponible en DroidDeck. La prueba verifica el hash del APK instalado, autoriza una conexión local por ejecución y acuerda claves efímeras con Noise KK. La autorización caduca a los 15 segundos. El productor ejecuta un PE x64 de prueba y envía lotes de dibujo de Direct3D 11. El receptor traduce los shaders DXBC, dibuja con Vulkan y devuelve el estado de XInput. Deslizar un dedo en la mitad izquierda y pulsar la derecha permite comprobar el eje y A. Sin esa interacción los bits correspondientes permanecen a cero.

La ruta de Direct3D 11 transmite los programas y recursos cuando se crean. Permite cambiar de programa, actualizar geometría, índices y constantes, muestrear texturas 2D con niveles, arreglos y cubos y ejecutar copias de texturas. El cómputo admite texturas RGBA8 de dos y tres dimensiones. El dibujo puede muestrear los resultados en la GPU. El receptor devuelve al invitado los datos de las texturas intermedias cuando este solicita su lectura. La sesión mantiene la instalación del juego y las credenciales de Steam fuera del APK.

El formato de los mensajes de Direct3D 11 cambió. Usar el productor y el APK de laboratorio de la misma compilación. La batería de [pruebas en Mac](../docs/mac.md#direct3d-11-entre-procesos) cubre estas operaciones. Queda repetirlas en la Legion. Las [consultas de eventos y tiempos de GPU](../docs/mac.md#consultas-de-gpu-en-direct3d-11) pueden volver al productor junto con el estado del mando. Las marcas de tiempo requieren soporte del adaptador Vulkan.

## Presentación local con Direct3D 12

`BLACK_PROBE_D3D12=1 android/build` genera `target/display-d3d12/Black.apk`. Cambia el tercer botón para ejecutar `probes/present12.c` con la misma superficie y el mismo canal de entrada. Esta prueba admite una cola directa, DXGI con dos o tres búferes RGBA8 y presentación a tamaño fijo. Al finalizar 1.800 cuadros devuelve `0xd1200708` sin mando o `0xd1270708` después de detectar la conexión, el botón A y un eje.

## Presentación desde otro proceso con Direct3D 12

`BLACK_PROBE_D3D12=1 android/build --lab` genera `target/display-lab-d3d12/Black.apk`. Después de instalar ese APK de DroidDeck Black y abrirlo, ejecutar `BLACK_PROBE_D3D12=1 tools/lab-test "$SERIAL"`. La prueba inicia un PE de ensayo desde el proceso externo. Tocar la superficie durante el dibujo para verificar el eje y el botón A a través de XInput.

El receptor verifica los programas DXBC con el traductor de Black y reutiliza la geometría y los estados de dibujo. La ejecución de listas y la presentación van por separado para que la aplicación pueda esperar una señal antes de presentar el primer cuadro. Se envían comandos y eventos de entrada. Los píxeles de salida solo regresan cuando el programa solicita una copia de lectura. La sesión de presentación no incluye credenciales de Steam.

Con ese mismo APK de laboratorio de Direct3D 12, `BLACK_TEST_TEXTURED12=1 tools/lab-test "$SERIAL"` prepara el programa de texturas de 1.800 cuadros. Se esperan tres cargas de imagen, 199.680 bytes de texeles y un retorno entre `0xd1300708` y `0xd1370708` según la entrada registrada. Este recorrido se ha comprobado [en dos procesos de la Mac](../docs/mac.md#presentación-de-direct3d-12-entre-procesos). Queda validarlo en Android.

Con `BLACK_TEST_FILTER12=1 tools/lab-test "$SERIAL"`, el programa dibuja en una textura BGRA8 y usa un shader de cómputo para intercambiar rojo y azul al escribir en otra textura RGBA8. Luego dibuja el resultado en la pantalla. Los 1.800 cuadros deben requerir dos cargas de imagen que suman 32 bytes de texeles. El retorno esperado es `0xd1400708` sin entrada o `0xd1470708` con conexión, botón A y movimiento de un eje. Las [pruebas entre procesos](../docs/mac.md#superficies-intermedias-entre-procesos) se ejecutaron en la Mac. Falta probar este recorrido en la Legion.

El receptor admite un flujo de vértices con hasta 16 atributos, una instancia por dibujo, búferes de geometría de hasta 64 MiB y lotes de hasta 32.768 órdenes y 8 MiB. Las cargas de CPU pueden compartir la lista con el dibujo o cómputo. Las operaciones de lectura de superficies y del búfer de presentación RGBA8 devuelven hasta 128 MiB de texeles por lista, en orden y tras la señal de finalización de la GPU. La [prueba de lectura](../docs/mac.md#lectura-de-texturas-desde-el-juego) se ejecuta en la Mac. Los destinos de dibujo RGBA8 y BGRA8 y los de cómputo RGBA8 admiten un nivel. La caché del receptor admite 256 entradas y hasta 256 MiB de texeles. Las superficies que solo existen en el receptor se conservan entre envíos mientras tengan referencias. El protocolo cambió junto con el receptor. Usar el APK y el productor de la misma revisión.

Con el APK de laboratorio coincidente instalado, `tools/legion-cycle SERIAL hades --display --wait-idle --game-args hades=/MSAA=false` inicia una prueba con Steam. Comprueba el paquete `com.danielg.droiddeck.black` y el hash de la APK antes de solicitar la sesión. El primer plano se solicita al recibir la oferta del motor y la conexión requiere la autorización de uso único habitual. Sin `--display`, las pruebas del ciclo siguen fuera de pantalla. Usar la misma revisión para el motor y el receptor.

El receptor de D3D12 acepta cargas de bloques BC, canales R8 y RG8, color RGBA16 flotante y vistas de profundidad D32. Las vistas lineal y sRGB de una imagen compatible comparten el contenido. Se limita la geometría transmitida a los formatos y flujos admitidos por el laboratorio.
