# Primera prueba en la Legion TB323FU

12 de diciembre de 2026. Binario ARM64 de consola, ejecutado desde un directorio temporal. No se instaló ni actualizó ninguna aplicación. Las copias de los ejecutables se leyeron sin alterar la biblioteca Steam. El modo experimental de AVX estuvo activo. Las pruebas de arranque no miden FPS.

| Programa | Instrucciones x86 ejecutadas en bloques ARM64 | Resultado observado |
| --- | ---: | --- |
| Prueba de Windows del repositorio | 213.027 | Retornó 0x6302f898, comprobado por separado |
| Castlevania Belmont’s Curse | 146.980.881 | Steam no encuentra el cliente y pide abrir una URL de Steam |
| Hades II, Ship | 84.409.572 | La misma solicitud de Steam |
| Ghost of Tsushima DIRECTOR’S CUT | 6.859.310 | Llegó a la primera solicitud de hilo mediante `_beginthreadex` |

Se cuentan las repeticiones de los bucles. La columna excluye operaciones especiales que resuelve el despachador. El resultado de Steam se comprobó también en la traza de llamadas del host. Black se detiene antes de lanzar un proceso externo. El arranque de Ghost depende del reloj, de modo que el recuento puede variar.

## Rendimiento

Ocho pasadas por caso, en orden A B B A A B B A. Cada pasada empieza con la caché de bloques vacía. Se cronometra la ejecución desde TLS y el punto de entrada, incluida la compilación. La carga del archivo, el mapeo inicial y la comparación posterior quedan fuera del tiempo. La primera pasada registra las lecturas del reloj que recibe el programa y las otras siete las repiten. Se comparan registros, bytes de la memoria invitada, ventanas de memoria, dirección final, cantidad de llamadas y causa de parada. Se excluye el presupuesto interno de bloques restantes.

| Programa y cambio medido | Control en µs | Optimizado en µs | Medianas en ms |
| --- | --- | --- | --- |
| Castlevania, enlace de bloques | 521050, 480486, 479386, 480591 | 122581, 121099, 121985, 123152 | 480,5 → 122,3 |
| Hades II, enlace de bloques | 352759, 317103, 313796, 314073 | 99156, 101386, 99072, 99339 | 315,6 → 99,2 |
| Ghost, continuar después de escribir datos | 1455785, 1534442, 1380697, 1425877 | 344868, 367898, 367292, 358360 | 1440,8 → 362,8 |

Los tres casos coincidieron en las ocho pasadas. En Ghost los bloques compilados bajaron de 253.750 a 57.018. Ampliar de 4.096 a 16.384 entradas la caché antes de esta optimización apenas redujo las compilaciones en el host. Se conservan 4.096 entradas.

En los dos primeros casos la comparación termina al pedir Steam. En Ghost termina justo antes de crear el primer hilo. Cada comparación mide un cambio dentro de Black y solo vale para la parte ejecutada. No se hizo una comparación de rendimiento con DroidDeck.

## Segunda prueba en el mismo dispositivo

El ejecutable de cálculo siguió dando `0x6302f898`. Castlevania y Hades II se detuvieron en la misma solicitud de Steam con los mismos recuentos. Ghost inició tres hilos secundarios y ejecutó seis cambios de contexto. Leyó la versión desde los recursos de su propio PE. Se detuvo en `CreateDirectoryW` tras 6.890.212 instrucciones y 3.736 llamadas a funciones importadas. La prueba sigue sin acceso de escritura al sistema de archivos del dispositivo desde el juego.

El programa de sincronización comprobó el identificador del hilo, TLS, el último error y la espera de un evento con reinicio automático. Hubo cuatro cambios de contexto y el resultado fue `0x2a`. Los hilos son cooperativos y estas pruebas no miden escalado entre núcleos.

El programa gráfico x86-64 de Windows usó Direct3D 11 para aplicar dos colores a una textura de 127 × 65 en la Adreno 840. Tras cada borrado, pidió una copia de lectura y comprobó los 8.255 píxeles. Retornó `0x407e` (16.510 comprobaciones). Usa el controlador Vulkan de Android. El resultado verifica esa secuencia de operaciones fuera de pantalla. Ningún juego llegó a generar un cuadro.

## Agrupación de bloques en las páginas del JIT

El modo `--compare-pages` mantiene habilitados el enlace de bloques y la continuación tras escrituras de datos. El control reserva memoria ejecutable por bloque. La variante agrupa bloques alineados a 16 bytes hasta llenar una página del sistema. Se mantuvieron los mismos puntos de corte y el orden A B B A A B B A. Las 24 ejecuciones coincidieron con sus respectivos controles.

| Programa | Control en µs | Agrupado en µs | Medianas en ms | Reservas de memoria durante la prueba |
| --- | --- | --- | --- | --- |
| Ghost | 384505, 382626, 395484, 340365 | 270497, 295245, 300453, 284459 | 383,6 → 289,9 | 57.018 → 14.651 |
| Castlevania | 138302, 121725, 122214, 120772 | 119438, 119382, 118323, 118967 | 122,0 → 119,2 | 1.836 → 271 |
| Hades II | 115287, 102109, 100904, 101709 | 98049, 97247, 97316, 97231 | 101,9 → 97,3 | 1.323 → 200 |

En Ghost se redujo un 24,4 % la mediana de este tramo. Las otras dos diferencias son menores y solo hay cuatro muestras por variante. Se cuentan las llamadas acumuladas a `mmap` del JIT. No se midió el pico de memoria. Las comparaciones iniciales corresponden al commit `4ec2903`, anterior a la agrupación.

## Registro de arranque

Con las carpetas y los archivos temporales de Black, Ghost escribió su propio registro de arranque. En la ejecución aislada alcanzó `SteamAPI_RestartAppIfNecessary` con 6.912.335 instrucciones, cuatro hilos y seis cambios de contexto. Los demás juegos volvieron a solicitar la apertura de Steam. Estas ejecuciones desde ADB no tienen acceso a la sesión de Steam de la aplicación.

## Prueba iniciada por Steam en la Legion

Usamos el cliente de la instalación existente de DroidDeck en modo sin conexión. El lanzador de Black consultó la biblioteca y el cliente lanzó cada título con sus propios identificadores de Steam. Dentro del proceso ARM64, la biblioteca de Valve abrió un canal al cliente, obtuvo el usuario de esa conexión, comprobó el identificador del juego y confirmó la suscripción. El juego se ejecutó con el traductor de Black. No se compiló ni instaló un APK.

| Juego | Instrucciones x86 en bloques ARM64 | Última operación observada |
| --- | ---: | --- |
| Castlevania Belmont’s Curse | 146.981.330 | El arranque de Windows solicitó abrir Steam con `ShellExecuteA` |
| Hades II, Ship | 84.410.021 | La misma solicitud de apertura de Steam |
| Ghost of Tsushima DIRECTOR’S CUT | 6.913.046 | Solicitó `SteamAPI_RegisterCallback` tras conectar cuatro interfaces |

Se impidió el relanzamiento recursivo de Castlevania y Hades II. Falta implementar el descubrimiento del cliente que esperan sus ejecutables de Windows. En Ghost, el arranque alcanzó `SteamAPI_Init` y obtuvo las interfaces `STEAMAPPS_INTERFACE_VERSION008`, `SteamUser023`, `SteamUtils010` y `SteamFriends017`. Black traduce un subconjunto de sus métodos y detiene la ejecución cuando encuentra uno pendiente. Se observaron cuatro hilos y seis cambios de contexto. El siguiente paso para Ghost es registrar y despachar eventos de Steamworks a las funciones x86-64 del juego, con el formato de datos y la convención de llamada de Windows. Aún falta llegar a la carga de recursos y la inicialización de los gráficos del juego.

Se verificó al terminar que las tres opciones de lanzamiento estaban vacías, que el cliente conservaba el modo sin conexión y que no quedaban directorios de prueba en la tablet. Los contadores muestran el recorrido del programa en esa ejecución. No sirven para estimar el porcentaje de compatibilidad ni la velocidad de los cuadros.

## Lectura de archivos de juego y Direct3D 12

La Legion pasó 34 pruebas unitarias y los cuatro ejecutables de prueba. El programa de Direct3D 12 comprobó 15.423 píxeles en una textura de 97 × 53 en la Adreno 840. Hizo dos borrados con colores diferentes y una transferencia con un patrón que el programa escribe después de cerrar la lista de comandos. La textura recibió filas de 768 bytes de paso y devolvió filas de 512. El resultado fue `0x3c3f`. La transferencia de ida y vuelta usa un envío Vulkan y una espera. No se presentó un cuadro en la pantalla.

Con la sesión sin conexión de Steam, Castlevania y Hades II encontraron el proceso del cliente y leyeron su biblioteca de Windows instalada. Ambos llegaron al límite original de 50 millones de bloques. Al ampliar ese límite, Hades II llegó a solicitar una lectura de memoria en la base del módulo de Steam después de 1.913.711.890 instrucciones en bloques traducidos. Aún falta respaldar esa dirección con la imagen de la biblioteca.

Ghost registró callbacks y consultó las interfaces de Remote Play, almacenamiento y estadísticas a través del cliente real. Alcanzó la llamada `crs_start_handler` de la biblioteca `crs-client.dll` instalada con el juego tras 6.941.189 instrucciones y 4.554 llamadas a funciones importadas. Todavía no llegó a iniciar el renderizado. La prueba unitaria del receptor de callbacks verificó la entrega de un evento y la baja de un resultado de una única llamada. Falta validar esos dos caminos con eventos de los juegos.

## DLL, permisos de memoria y sincronización

Los dos ejecutables de `tools/check-dll` devolvieron 42 en la Legion. Comprueban la reubicación de una biblioteca cuya dirección preferida coincide con la del ejecutable, la resolución de símbolos por nombre y ordinal, las notificaciones del cargador y el almacenamiento local por hilo. Para repetir la ejecución en el dispositivo, después de compilar los ejemplos se puede usar lo siguiente.

```sh
BLACK_TEST_DLL=target/library-probe/Check.dll tools/android-test "$SERIAL" target/library-probe/{static,dynamic}.exe
```

Un ejecutable de prueba también cargó la biblioteca UnityPlayer de la instalación local, completó DllMain y encontró UnityMain por nombre y por ordinal. La prueba devolvió 42 tras 375.486 instrucciones y 2.950 llamadas al sistema. No invocó UnityMain.

El JIT ahora distingue el rango de código del ejecutable y los de cada DLL. Para comprobar el efecto se compiló el ejemplo de `tools/check-windows` y se ejecutó con las versiones anterior y posterior al cambio en orden A B B A. Cada grupo consta de una pasada de calentamiento y cinco medidas. Las medianas corresponden a diez ejecuciones por versión sobre la Legion, antes de añadir el control de páginas de solo lectura de la imagen principal.

| Variante con 35.000 iteraciones | Anterior en µs | Nueva en µs | Retornos al despachador | Resultado |
| --- | ---: | ---: | --- | --- |
| Sin DLL | 539 | 561,5 | 3 → 3 | `0x48c678d9` |
| Con DLL en una dirección alta | 31.362 | 1.583,5 | 70.012 → 13 | `0x48c678d9` |
| Con la misma DLL y escritura de código | 33.509 | 1.296 | 70.023 → 21 | `0x8987835f` |

La variante sin biblioteca fue algo más lenta. Las otras dos evitaron que cada escritura en la pila interrumpiera la ejecución del código traducido. Los tres resultados y los recuentos de instrucciones coincidieron con los controles. Los tiempos incluyen la carga de la DLL cuando corresponde y no representan cuadros de juego.

## DXGI y DroidDeck Black

La Legion pasó las siete pruebas de `tools/android-probes`. El programa que enumera el adaptador observa una Adreno 840 con Vulkan 1.4.295 y crea dispositivos D3D11 y D3D12 sobre el mismo adaptador. El catálogo procede de Vulkan. La pantalla de 1920 × 1080 que expone DXGI es virtual.

Se instaló DroidDeck Black en un paquete independiente. El programa x64 de Direct3D 12 ejecutó 250.363 instrucciones y 60 llamadas de API, presentó una textura con el patrón de prueba y devolvió `0x3c3f`. Android impidió al proceso de Steam conectar directamente con el presentador de otro paquete. La prueba gráfica integrada se ejecuta en dos procesos de Black y no requiere acceso a Steam. Falta enlazar el camino de los juegos con la pantalla y la entrada de Android.

En la sesión real autorizada de Steam, Castlevania llegó a `RoInitialize` y `CommandLineToArgvW` dentro de UnityPlayer. Hades II inicializó semáforos después de autenticar el arranque. Black informa a ambos programas de los límites del entorno invitado. En particular, todavía no admite iniciar procesos auxiliares de Windows.

## Arranque y memoria dispersa

En la prueba sintética de arranque se agruparon traducciones contiguas, destinos de llamadas y la continuación de operaciones de cadenas. La mediana en frío pasó de 46.843 a 10.516,5 µs con el mismo resultado `0x85c0605e`. Con el código ya traducido, las medianas fueron 2.852,5 y 2.861 µs. Se alternaron cuatro grupos en orden ABBA, descartando la primera ejecución de cada grupo. Los dos programas se generan con `tools/check-startup`.

Con un índice por segmentos de 64 KiB, ocho pares de ejecuciones del programa de acceso disperso fijados al núcleo 7 dieron estas medianas. Sin regiones adicionales, 359,5 y 364,5 µs. Con 64 regiones, 4.504 y 2.907 µs. Con 1.024 regiones, 33.576,5 y 7.616 µs. Sin fijar núcleo el ensayo sin regiones varió más y hubo regresiones del 10 y del 19,5 %. Las pruebas de juegos dejan al sistema elegir núcleo.

La reserva virtual del proceso de Black mantiene estable la base de la memoria invitada y evita copiar toda la imagen al crecer. Las páginas físicas se asignan al usarlas. Ghost superó una asignación de 548 MiB y llegó a ocho hilos invitados. El motor todavía usa un solo hilo ARM para ejecutarlos.

## Presentación continua de Direct3D 11

El programa x64 dibujó 1.800 cuadros por ejecución a 960 × 540 y devolvió `0x70708` en las cuatro corridas con entrada táctil. En orden ABBA se midieron 74,75, 81,88, 77,91 y 73,55 FPS. Android cambió la frecuencia del panel durante la prueba. El percentil 95 del intervalo observado por el compositor fue de 17 ms en las cuatro corridas. En A se registraron 1.800 tiempos de presentación distintos y en B, 1.799. El modo B permite que la CPU prepare un cuadro por adelantado y puede demorar la lectura del mando un cuadro. Esta prueba no mide los FPS de los juegos. No se conectó un mando físico.

## Ejecución de shaders y ventanas

Las diez pruebas x64 de `tools/android-probes` devolvieron los códigos esperados. La prueba de texturas D3D11 validó 12.288 píxeles de tres pasadas, con cambios de constantes y filtros. La de geometría comprobó 18.432 píxeles tras 24 dibujos con índices de 16 y 32 bits. Un ejecutable aparte actualizó un índice para que apuntara fuera del búfer. Black rechazó el dibujo. También se comprobaron en Android `target/user32.exe` y `target/display.exe`, con callbacks x64, mensajes entre hilos, temporizadores y consulta del monitor.

La prueba de Hades II con la sesión autorizada de Steam llegó a seis hilos y a la enumeración por preferencia de GPU. El juego pidió `IDXGIFactory6`, leyó `IDXGIAdapter4::GetDesc3` y solicitó crear un dispositivo de Direct3D 12 con niveles 12.1 y 12.0. Al rechazarse ambas llamadas, el juego informó que no pudo inicializar el renderizador. La Adreno 840 anuncia en Vulkan ocho destinos de color, 2.048 capas de imagen y hasta 1.024 invocaciones por grupo de cómputo. Esas propiedades por sí solas no garantizan ningún nivel de funciones de Direct3D.

En el análisis estático con `tools/check-coverage`, el emisor AArch64 aceptó 835.942 de 836.142 instrucciones de Hades II, 3.611.908 de 3.655.112 de Ghost y 5.768.361 de 5.773.101 de UnityPlayer. Las nuevas operaciones SIMD incluyen sumas horizontales, desplazamientos empaquetados por inmediato, multiplicación sin signo y operaciones escalares VEX. La muestra de UnityPlayer cubre el motor. Se excluyó el ejecutable de Castlevania porque solo 13 rangos de funciones se decodificaron por completo.

## Arranque desde Steam y ejecución gráfica en la Legion

El cliente de Steam de DroidDeck confirmó propiedad e instalación en cada lanzamiento. Black ejecutó los archivos x64 desde esa sesión. Al terminar se comprobaron las opciones de lanzamiento y la retirada del directorio temporal. No se incluyen copias de los juegos ni de sus bibliotecas.

- Castlevania abrió 22 hilos y creó un dispositivo Direct3D 11 desde Unity. La prueba detectó una llamada pendiente a `ClearState`. La sonda de estado cubre el restablecimiento del contexto y la liberación del dispositivo.
- Hades II alcanzó 6.150.049.342 instrucciones en el perfil experimental de Direct3D 12. Creó una cola y varias señales de sincronización, grabó y cerró una lista y se detuvo al solicitar un segundo asignador.
- Ghost of Tsushima utilizó el runtime de C++ de Steam y el controlador expuesto por Vulkan. Tras conectar SetupAPI y el registro con DXGI, identificó la Adreno 840, consultó la memoria de vídeo y solicitó Shader Model 6.6. La consulta de esa característica falló tras 180.209.445 instrucciones, con 71.535 bloques compilados en ocho hilos.

La muestra estática creció al incluir GameAssembly de Castlevania. El emisor ARM64 aceptó 835.942 de 836.142 instrucciones decodificadas en Hades II, 3.613.774 de 3.655.112 en Ghost, 5.770.265 de 5.773.101 en UnityPlayer y 11.564.435 de 11.565.779 en GameAssembly. El conjunto suma 21.784.416 de 21.830.134 posiciones. Esa medición excluye las funciones que el analizador no pudo recorrer. Tampoco valida la semántica de los bloques ni las APIs invocadas.

Con `BLACK_PROFILE=1`, tres ejecuciones de Castlevania hasta la misma espera dieron 2.461.522.566 instrucciones, 367.758.321 despachos y 35.614 bloques compilados. Al restringir la invalidación a rangos modificados, los vaciados por llamada externa bajaron de 57.145 a 26.462 y las entradas al despachador de 3.838.903 a 3.132.967. Una segunda posición para resolver colisiones redujo estas últimas de 222.024 a 49.110 y dejó 2.958.809 entradas. Los tiempos individuales con instrumentación fueron 3.059.733, 2.683.121 y 2.730.470 µs. Falta una serie sin instrumentación para estimar la diferencia de tiempo.

En la variante de laboratorio, el triángulo de Direct3D 11 enviado desde el proceso externo completó 1.800 cuadros con Vulkan. Se comprobaron la conexión, el botón A y un eje de XInput mediante entrada táctil. El programa devolvió `0x70708`, con 84,75 cuadros/s de media, p50 de 16,25 ms y p95 de 17,25 ms. La pantalla cambió de frecuencia durante la prueba. Estas cifras corresponden a la sonda. Ninguno de los tres juegos ha presentado un cuadro verificable.

## Presentación de Direct3D 12, DXIL y nuevos puntos de arranque

El programa x64 de presentación local dibujó 1.800 cuadros en cada modalidad en la pantalla de la Legion. En B se midieron 74,7 cuadros/s y el código de retorno fue `0xd1200708`. Dos toques breves no quedaron registrados. En A se midieron 76,5 cuadros/s y el retorno fue `0xd1270708`. La pulsación sostenida cambió la posición y el color del triángulo. El programa observó conexión, botón A y movimiento de eje a través de XInput. Sin repeticiones suficientes para comparar las modalidades. La entrada fue táctil y no se utilizó un mando físico.

En el mismo dispositivo, las variantes DXBC 5.0 y DXIL 6.6 del programa de dibujo comprobaron 36.864 píxeles cada una. Ambas devolvieron `0x9000` después de 1.172.866 instrucciones y 121 llamadas. En el Mac ARM64, con once muestras de 2.000 pares, la mediana de traducción y enlace del par de shaders fue 18,09 µs para DXIL y 2,25 µs para DXBC. La cobertura actual de DXIL se limita a aritmética básica, entradas y salidas de vértices y píxeles con control de flujo lineal.

La prueba de transferencia de Direct3D 12 en la Legion devolvió `0x3c3f` tanto con una sola lista como al separar escritura y copia en dos listas. La variante ampliada verifica dos asignadores, colas, eventos, señales, búferes de carga independientes y mapas anidados. Los búferes se reservan en memoria del proceso x64 y la página de Vulkan se obtiene al incluir una transferencia o un dibujo. Las colas directas comparten la cola física. La espera de una señal futura que aún no se ha enviado sigue sin implementarse.

- Hades II avanzó de la segunda lista a las consultas de distribución de memoria y a la reserva de un primer búfer de 8 MiB. La siguiente llamada pidió otro búfer.
- Castlevania superó las consultas de formatos y tiempos de GPU, la creación de búferes, los datos privados y una conversión de dos valores de doble precisión a enteros. Tras 2.466.565.938 instrucciones pidió una textura sRGB 4 × 4 con tres niveles de detalle. Una prueba independiente ya verificó toda la cadena, regiones parciales y BC1 en la Legion.
- Ghost of Tsushima pasó las consultas de Shader Model en el perfil experimental. Se comprobaron la enumeración del adaptador por LUID y varias colas de comandos. El registro del juego confirmó la inicialización de Steam y DXGI. A las 183.729.069 instrucciones, la carga de la imagen de fondo del lanzador falló y el proceso terminó con código 1. El resultado de inicializar DXGI no prueba que el juego haya presentado un cuadro.

## Publicación del código ARM64 y presentación externa de Direct3D 12

La prueba x64 de arranque de una DLL compiló 141.321 bloques. Las 21 ejecuciones intercaladas devolvieron `0x2104efa7` tras 1.695.768 instrucciones. Con siete muestras por variante, las medianas fueron 680.258 µs y 70.657 mapeos en el control, 551.066 µs y 411 mapeos al agrupar en tramos de 16 KiB y 552.768 µs y 2.049 mapeos con agrupación de 4 KiB. Se eligió la variante de 16 KiB. Una repetición posterior con `tools/check-heavy` en la Legion dio 627.015 µs y 411 mapeos. La prueba mide la traducción en frío, con páginas de escritura y ejecución separadas en el tiempo.

El PE de Direct3D 12 se ejecutó desde el proceso externo de laboratorio con el APK independiente en primer plano. El receptor presentó 1.800 cuadros a 960 × 540 en la Legion. El cliente midió 95,89 cuadros/s. El programa devolvió `0xd1270708`, con XInput conectado, botón A y movimiento de un eje a través de la pantalla táctil. La prueba usa geometría sintética. Falta ensayar un mando físico. Las tres variantes sin pantalla de dos y tres búferes, incluidas las dos a 1920 × 1080, devolvieron `0xd1200708`.

Con la sesión autorizada, las ejecuciones de los juegos avanzaron hasta estos puntos antes de presentar imágenes.

- Ghost of Tsushima obtuvo dos búferes RGBA8, configuró SDR mediante IDXGISwapChain4 y creó las dos vistas de renderizado. Solicitó una tercera textura con acceso de escritura desde shaders a las 183.893.543 instrucciones. Los 144.248 bloques de código usaron 1.964 mapeos.
- Hades II inicializó tres búferes BGRA8 y la asociación de la ventana con DXGI. La solicitud de calidad del formato BGRA sin tipo devolvió un nivel para una muestra. A las 6.150.037.958 instrucciones solicitó otra textura de ese formato para dibujar.
- Castlevania creó una textura con tres niveles y la vista de lectura desde shaders. A las 2.466.830.926 instrucciones pidió una textura intermedia de escritura por CPU de 64 × 64 RGBA8.

Se comprobaron 26 programas x64 en Android y se rechazaron tres entradas inválidas. Pasaron 122 pruebas unitarias en Android y 130 en el anfitrión, con una omitida en cada caso. Tras cada lanzamiento se comprobaron las opciones vacías de Steam y la limpieza de los directorios temporales.

## Transferencias y creación de texturas de Unity

El 12 de diciembre de 2026, antes de pasar al desarrollo local en Mac, pasaron 135 pruebas unitarias en la Legion y quedó una omitida. El programa x64 `stage11` comprobó la escritura y lectura con texturas intermedias y devolvió `0x53544731`. `present11` completó 1.800 presentaciones fuera de pantalla y devolvió `0x708`. En Direct3D 12, `memory12` devolvió `0x4d454d31`. Se comprobaron también los rechazos de una copia fuera de rango, un recurso liberado y una transición de estado incorrecta.

Castlevania superó la textura intermedia de 64 × 64. Tras 2.466.991.198 instrucciones, 52.415 bloques compilados y 22 hilos invitados, Unity intentó crear un cubo sRGB de 1 × 1 con seis caras y datos iniciales. El soporte de cubos y las superficies auxiliares solicitadas por Hades II y Ghost of Tsushima se probaron después en [Mac](mac.md). Todavía hay que repetir esos arranques en la Legion. Las opciones de lanzamiento quedaron vacías y se retiraron los archivos temporales de la prueba.

## Pruebas del 13 de diciembre de 2026

La Legion TB323FU ejecutó 177 pruebas unitarias iniciales, con dos omitidas. Los PE x64 de módulos, TLS, mezcla de colores de Direct3D 11, adaptador, volúmenes sRGB y matrices de cubos devolvieron los resultados esperados en la Adreno 840. Se reutilizó la sesión autorizada de Steam con renderizado fuera de pantalla, sin reemplazar ninguna aplicación.

- Hades II creó tres búferes BGRA y su imagen auxiliar. DXGI reportaba 15.349 MiB compartidos frente a 11.238 MiB físicos. Al limitar la parte compartida a la mitad de la memoria física del invitado, la lectura pasó a 5.619 MiB, pero siguió el aviso de memoria insuficiente. Al exponer los procesadores disponibles se superó la comprobación inicial. El juego registró el arranque de gráficos a 1920 × 1080 y el comienzo de la carga de shaders. Superó `CoGetMalloc` y pidió `InitOnceExecuteOnce` tras 6.151.203.800 instrucciones.
- Ghost arrancó con `-nolauncher`. La reproducción local de los cinco rechazos de Direct3D 12 identificó una configuración de mezcla alfa. Tras la corrección se repitió el arranque y desaparecieron esos rechazos. Se alcanzó `CoCreateGuid` a través de una DLL de contrato de Windows.
- Castlevania superó las texturas de cubo y volumen, la comparación SIMD de cadenas y `CompareStringEx`. Se detuvo al escribir 16 bytes con una instrucción sin requisito de alineación. La dirección comenzaba seis bytes antes del límite entre dos asignaciones con permiso de escritura. El problema se reprodujo con 35 hilos invitados.

En la primera prueba de `tools/legion-cycle`, DroidDeck cerró Steam durante la preparación del segundo juego. Se verificó que la opción de lanzamiento de Hades II quedara vacía. El coordinador ahora lee `returnAfterGame` y espera el estado inactivo cuando corresponde. El segundo ciclo ejecutó Castlevania y Ghost seguidos, con restauración confirmada en ambos. Estas ejecuciones aún no verifican la presentación de imágenes ni los controles de los juegos.

### Arranques consecutivos y tiempo de preparación

La escritura SIMD de Castlevania se reprodujo también con un programa mínimo que cruza dos páginas de una reserva dispersa. Black reúne las regiones compatibles al producirse el fallo de acceso. Los casos con la página vecina protegida conservan el error. Tras superar el límite inicial de 500 millones de bloques, Unity solicitó la cadena de presentación de Direct3D 11. Su primera solicitud de dos búferes con espera de cuadros fue rechazada. Se reprodujo la solicitud en `wait11`.

Hades II superó `InitOnceExecuteOnce` y `log2`, terminó de agregar sus shaders y solicitó su primera configuración de mezcla. El estado capturado se reprodujo en la Mac. Tras aceptar la mezcla independiente con un solo destino, el rechazo en la Legion pasó al bloque 16 de DXIL. Ghost superó las llamadas de versión del sistema y pidió la conversión de texto ANSI a Unicode de NTDLL.

Se combinaron la comprobación del ejecutable y la creación del directorio temporal, así como la transferencia del binario y la del lanzador. El proceso de control de la tablet comprueba los marcadores de inicio y finalización cada 30 ms. Se mantiene una comprobación independiente de la restauración de Steam. En dos ciclos consecutivos con los tres juegos, los tiempos dentro de `steam-test` fueron los siguientes.

| Juego | Antes | Después | Dentro de Black después |
| --- | ---: | ---: | ---: |
| Castlevania | 22,69 s | 18,11 s | 6,45 s |
| Hades II | 23,93 s | 19,51 s | 7,86 s |
| Ghost | 21,17 s | 16,38 s | 0,85 s |

Se registró una ejecución por juego y versión con 1.200 millones de bloques como máximo. Cambiaron también los puntos de parada. Estos tiempos excluyen la compilación y los reinicios de Steam entre juegos. La diferencia observada de 13,79 segundos en los tres lanzamientos requiere más muestras para estimar el ahorro habitual.

### Comprobación en el dispositivo del 13 de diciembre

La prueba de Android pasó 215 casos unitarios y omitió dos ensayos optativos. Con `tools/android-probes "$SERIAL" --reuse-pe wait11 blend12 blend11 threads modules registry gdi volume11-srgb cube11 copycube triangle66` pasaron los once PE ya probados en la Mac. El conjunto de la Mac pasó 113 casos. El ciclo de los tres títulos duró 134,84 s, incluidos 16,14 s de compilación. El controlador confirmó las tres restauraciones de opciones de Steam.

- Ghost superó la conversión de cadenas y la [consulta nativa de contratos](https://ntdoc.m417z.com/apisetqueryapisetpresenceex) del subconjunto implementado. Solicitó `CreateIoCompletionPort`.
- Castlevania obtuvo los búferes de presentación y la espera de cuadros. Solicitó una vista sRGB sobre el destino RGBA8 y una vista de lectura para shaders. La primera devolvió un error de formato y la segunda detuvo la ejecución.
- Hades II superó la lectura de metadatos y la tabla de tipos con nombre de DXIL. Un programa HLSL propio de la Mac, `tinted`, reproduce el mismo rechazo de `dx.op.cbufferLoadLegacy.f32`. En el juego aparece en el shader de vértices.

Estos resultados son de arranque, sin validar aún imágenes de una partida ni interacción dentro de los títulos.

### Constantes, vistas de lectura y eventos de E/S

Se verificaron 218 pruebas unitarias en la Legion con dos ensayos optativos omitidos. Pasaron los catorce PE seleccionados con `tools/android-probes "$SERIAL" --reuse-pe iocp cbv66 wait11 sampleback11 blend12 blend11 threads modules registry gdi volume11-srgb cube11 copycube triangle66`. En la Mac pasaron los 116 PE y se validaron 36 módulos SPIR-V. Los ensayos `cbv66` y `sampleback11` verifican valores de píxeles calculados con shaders propios.

El ciclo de los tres títulos duró 122,39 s. La repetición de Hades II y Ghost tras los cambios de multiplicación y suma y de creación de hilos duró 71,55 s. Se comprobaron las cinco restauraciones de opciones y el estado final IDLE de DroidDeck.

- Castlevania creó la vista de lectura del búfer de presentación. Unity pidió otra textura de 1920 × 1080, formato 27 (RGBA8 sin tipo) con uso combinado como destino y recurso de shader. Sigue pendiente también la vista sRGB de escritura.
- Hades II superó la carga de constantes y el rechazo de `dx.op.tertiary.f32`. La siguiente parada fue una constante de DXIL en la etapa de vértices. El traductor registró 6.216.239.909 instrucciones en 8,16 s.
- Ghost pasó la creación del puerto de finalización y llegó a crear hilos mediante el contrato de procesos. Black registró 16 hilos y la creación de la cadena de presentación de 1920 × 1080 fuera de pantalla. El hilo 15 se detuvo al intentar leer la dirección 8.

No se ha verificado un cuadro jugable ni los controles de los títulos.

### Diagnóstico de dos etapas

La Legion pasó 219 pruebas unitarias, con dos omitidas, y los 15 PE seleccionados al añadir `screen66`. Este último comprobó 36.864 píxeles. En Ghost la dirección relativa del fallo correspondió a `dstoragecore.dll`. Las llamadas recientes a almacenamiento local de fibras procedían del mismo hilo 15. La causa del puntero nulo sigue abierta.

En Hades II un solo arranque diagnosticó dos rechazos independientes. Se reprodujeron ambos mediante `project` y `screen` en la Mac. Tras implementar la marca `AllResourcesBound` y la entrada `SV_Position`, el siguiente arranque avanzó hasta la descripción del búfer de constantes del shader de vértices y la instrucción `dx.op.discard` del shader de píxeles. La ejecución de Black duró 7,835 s y el lanzamiento completo 18,766 s. El controlador confirmó la restauración de las opciones de Steam en los tres lanzamientos y el estado final IDLE.

### Recorte de fragmentos en Hades II

La prueba de Android pasó 219 casos, con dos omitidos. Los 16 PE de `tools/android-probes "$SERIAL" --reuse-pe iocp screen66 cutout66 cbv66 wait11 sampleback11 blend12 blend11 threads modules registry gdi volume11-srgb cube11 copycube triangle66` pasaron en la GPU de la Legion y en la Mac. `cutout66` comprueba las regiones descartadas y visibles en 36.864 píxeles de tres pasadas.

En el arranque real de Hades II se superó el rechazo de `dx.op.discard` y se llegó a `dx.op.sample.f32`. La traza del shader de vértices aclaró que el búfer del juego ocupa 128 bytes en `b0, space1`. La prueba de filas incompletas resolvió otro caso de la misma categoría. Falta enlazar el espacio correcto con la firma raíz y diferenciar registros del mismo número en espacios distintos. Se midieron 7,872 s dentro de Black, 19,418 s con el lanzador y 31,442 s para el ciclo completo. Quedaron verificadas la restauración de opciones y la vuelta a IDLE. No hubo un cuadro de juego verificable.

### Destinos de color en Unity y condiciones DXIL

La Legion con Adreno 840 pasó 222 pruebas unitarias, dos omitidas, y los 20 PE seleccionados. Entre ellos, `sample66` distinguió espacios de registros, `select66` cubrió condiciones en ambas etapas y `attachment11` y `attachment11-swap` comprobaron los valores de píxel lineales y sRGB con Vulkan fuera de pantalla.

- Con `9a3997e`, Hades II superó el muestreo y el acceso a la fila 7 de `b0, space1`. El siguiente fallo se reprodujo en una prueba local con una selección DXIL y una constante booleana. Tras implementar ambas, el ejecutable avanzó hasta la instrucción 3 en vértices y una función de varios bloques en píxeles. Fueron 7,951 s en Black y 19,996 s con el lanzador. Sigue pendiente la primera creación de un pipeline gráfico.
- En Castlevania, Unity creó la textura de color, el destino y la vista de lectura. Después solicitó una textura de profundidad y stencil de 1920 × 1080, formato DXGI 19 y enlace `0x40`. Se midieron 6,477 s en Black y 18,232 s con el lanzador.
- En Ghost, el hilo 15 recibió un argumento válido y leyó un valor no nulo en la ranura FLS 8. El acceso a la dirección 8 se produjo después, dentro de DirectStorage. Falta identificar el origen del puntero.

Steam confirmó la restauración de opciones en los cuatro lanzamientos. Ninguna prueba llegó a una partida.

### Profundidad, ramas y diagnóstico de carga

Pasaron las 229 pruebas activas, dos omitidas, y los 22 PE seleccionados en la Legion. `depth11` verificó 8192 píxeles, y `cast66` devolvió `0x9000` tras verificar 36.864 píxeles en tres pasadas. En la Mac pasaron los 124 PE, las 229 pruebas del núcleo y las 274 del laboratorio, con dos omitidas en cada compilación. Se validaron 50 módulos SPIR-V y 19 pruebas Python.

En la ejecución real, `BLACK_TEST_SHADER_PAIR=1 BLACK_MAX_BLOCKS=1200000000 tools/legion-cycle "$SERIAL" hades ghost castle` usó el entorno habitual de pruebas con el CRT local, Steam y Vulkan fuera de pantalla. La compilación incremental llevó 81 ms y el ciclo completo 115,013 s, incluidos los intervalos de cierre e inicio de Steam.

| Juego | Lanzador | Black | Último resultado |
| --- | ---: | ---: | --- |
| Hades II | 12,758 s | 8,152 s | Superó las dos etapas anteriores. Falló la traducción de `dx.op.isSpecialFloat.f32` en vértices. En la Mac se reprodujo el fallo con el par recuperado y se validó la etapa de píxeles. |
| Ghost of Tsushima | 15,316 s | 0,989 s | El puntero nulo procede de una lectura indirecta en el mismo bloque del hilo 15 de DirectStorage. Aún falta determinar su causa. |
| Castlevania | 11,505 s | 6,814 s | Creó dos vistas de profundidad y llamó a `OMSetRenderTargets`. Unity se detuvo al solicitar `DwmGetWindowAttribute`. |

Se confirmó la restauración de las opciones de los tres juegos, sin registros de recuperación pendientes. DroidDeck volvió a IDLE. Todavía no se verificaron cuadros jugables ni controles reales.

### Segundo arranque con el par de Hades II corregido

La Adreno 840 pasó los 23 PE seleccionados, incluido `indexed66`. Pasaron 231 pruebas unitarias y quedaron dos omitidas. El par de Hades II previamente rechazado se tradujo, se enlazó y se validó en la Mac antes de volver a usar la tablet.

- Hades II avanzó hasta un estado de pipeline con profundidad habilitada y formato DXGI 40 (`D32_FLOAT`). `tools/check-pipeline12` reprodujo ese rechazo en la Mac. Se midieron 7,922 s en Black y 20,614 s con el lanzador.
- Castlevania pasó la consulta de límites de ventana y llamó a las API de registro de entrada y notificación. La importación pendiente es `RegisterTouchWindow`. Se midieron 6,621 s en Black y 18,191 s con el lanzador.

El ciclo completo duró 73,948 s con 81 ms de compilación incremental. Se restauraron las opciones de ambos juegos y se confirmó IDLE. No se han verificado todavía gráficos de partida ni controles.

### Prueba de D32 en Direct3D 12 y registro de entrada

Pasaron 235 pruebas de núcleo, con dos omitidas, y 25 PE en la Adreno, incluidas ambas pruebas de profundidad D32. El ciclo de los tres juegos duró 118,449 s.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Hades II | 12,463 s | 8,104 s | Superó la validación del estado de profundidad. El siguiente par contiene una salida de píxeles `SV_Depth` que el traductor rechaza también en la Mac. |
| Castlevania | 11,469 s | 6,947 s | Superó el registro táctil y se detuvo en `MapVirtualKeyExA`. El registro aún no implica entrega de contactos de Android. |
| Ghost of Tsushima | 15,314 s | 0,960 s | El diagnóstico de la excepción del hilo 15 ubica el origen en una lectura desde el PEB en DirectStorage. Se desconoce todavía qué campo necesita. |

Las tres opciones de lanzamiento se restauraron. Se comprobó IDLE y temperatura de batería de 39,3 °C. Sigue pendiente la verificación de cuadros de juego y controles.

### Profundidad escrita por el shader

La Adreno pasó 26 PE y 235 pruebas de núcleo, con dos omitidas. La prueba `depth12-output` comprobó 4096 píxeles con profundidad escrita por el shader en lugar de la interpolada.

Hades II avanzó hasta la solicitud de una textura de 1284 × 724 de formato 97 (BC7_TYPELESS) y recuento de muestras cero. Ejecutó 6.225.233.427 instrucciones traducidas en 7,990 s de Black más 12,903 s de lanzador. Se restauraron las opciones y se comprobó IDLE. El chip informa soporte BC. Falta validar las vistas y la transferencia de la textura.

### Prueba de BC7, parámetros de proceso y teclado

En la primera salida de Ghost, Steam indicó READY y el control CDP falló antes de confirmar la opción temporal. La recuperación verificó que la opción estaba vacía y el controlador cerró la sesión. Ahora se vuelve a comprobar la disponibilidad de CDP después de la carga. Si se pierde una respuesta a una escritura, el programa consulta el resultado antes de continuar y nunca duplica la escritura ni el lanzamiento.

En el ciclo de `47e0513` pasaron 243 pruebas de núcleo (dos omitidas) y 32 PE en la Legion. Los tres lanzamientos restauraron sus opciones y se verificó IDLE al terminar. El ciclo completo duró 125,879 s con 63 ms de compilación incremental.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Hades II | 12,552 s | 8,237 s | Pasó el bloqueo de BC7. La siguiente textura era R8_TYPELESS de 1024 × 508 con recuento de muestras cero. |
| Castlevania | 12,766 s | 7,279 s | Después del teclado, Unity solicitó `GetLongPathNameW`. |
| Ghost of Tsushima | 16,311 s | 0,997 s | El hilo de DirectStorage superó la lectura nula y solicitó `AppPolicyGetThreadInitializationType`. |

Los ensayos de los juegos se realizan fuera de pantalla. Las pruebas de píxeles y de mando son programas propios y se contabilizan por separado.

### Avance después de comprobar la política del hilo

El hilo de DirectStorage superó la consulta de inicialización. Ghost llegó a `CreateThreadpool` en el hilo principal después de consultar la topología de la CPU. Se midieron 0,912 s en Black y 15,844 s en el lanzador. La salida dejó Steam en el menú y se interrumpió la espera de cierre entre juegos. Con la opción ya restaurada y sólo el menú activo se cerró la sesión y se comprobó IDLE. Ahora, si la espera de cierre automático alcanza 22 segundos, la herramienta admite continuar únicamente cuando se vuelven a confirmar la misma sesión Steam y su menú sin otra aplicación activa.

Los otros dos títulos se volvieron a lanzar por separado. Hades II superó R8, solicitó alineación pequeña y luego llegó a `strpbrk`. Castlevania pasó la consulta de ruta larga, detectó un símbolo inexistente que Black ofrecía en bcrypt y luego pidió el modo de error del hilo. En la última prueba conjunta pasaron 246 pruebas de núcleo con dos omitidas y los 38 PE seleccionados, incluidas las pruebas de búsqueda y de aislamiento entre hilos.

- Hades II avanzó hasta la conversión decimal `strtod` en el hilo 3. El juego ejecutó 6.233.512.316 instrucciones traducidas en 8,014 s más 13,367 s del lanzador.
- Castlevania superó la consulta de modo de error y alcanzó el límite de 1.200 millones de despachos en 10,430 s de Black más 12,510 s del lanzador. La última importación registrada fue `HeapAlloc`.

Se verificaron las dos restauraciones e IDLE.

Al repetir Castlevania con `BLACK_MAX_BLOCKS=2400000000`, Unity avanzó hasta `GlobalAlloc` tras 1.638.781.347 despachos y 7.611.654.758 instrucciones traducidas. Midió 12,133 s en Black y 12,260 s de lanzador. Se restauraron las opciones y se confirmó IDLE. Para las próximas pruebas de este juego hace falta superar el límite anterior de 1.200 millones. Aún no se confirmó un cuadro del juego.

### Esperas del grupo de hilos y lectura de profundidad

Con `13f1be4` pasaron 255 pruebas en Android, con dos omitidas, y 42 ejecutables de prueba. En `threadpool`, un hilo principal y un trabajador completaron 34 tareas con 12 cambios de contexto. Las tres pruebas de arranque siguientes usaron el mismo límite de 2.400 millones de despachos. Se verificaron las tres restauraciones y el estado IDLE.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 16,065 s | 0,952 s | Creó el grupo, configuró el máximo y pidió una espera con `CreateThreadpoolWait`. |
| Hades II | 12,680 s | 8,435 s | Pasó la conversión decimal y pidió una vista de textura para leer profundidad. |
| Castlevania | 12,525 s | 7,978 s | Al consultar el contexto de otro hilo, Black exigió una suspensión explícita. Esta ejecución quedó antes de la llamada a `GlobalAlloc`. |

Con `de5fcb4` pasaron 43 PE en la Legion, incluido `poolwait`. Ghost avanzó hasta una excepción de C++ después de una consulta de interfaz de Direct3D 12. La causa sigue abierta. Castlevania pasó la lectura de contexto y el punto de memoria anterior. Llegó a `RtlCaptureStackBackTrace` con 7.613.755.275 instrucciones traducidas, 12,363 s dentro de Black y 12,504 s en el lanzador. Una repetición de Ghost reprodujo la misma excepción.

La prueba `depth12-sample` verificó 4.096 píxeles de una textura D32 con lectura desde shader en la Legion, también con la vista de profundidad de sólo lectura activa. Pasaron los 44 PE seleccionados. Hades II superó el rechazo de la vista de profundidad y llegó a una superficie de color de 960 × 540 con formato R16G16B16A16_TYPELESS. El lanzador tomó 12,644 s y Black ejecutó 6.236.169.579 instrucciones en 8,368 s. Se confirmaron las restauraciones y la vuelta a IDLE.

### Diagnósticos de la pila y de Direct3D

Con `8491dff` el árbol aislado se verificó en 73,32 s y sus 143 PE pasaron en Mac. La comprobación incremental de lanzamiento sobre la misma copia tardó 58 ms. En la Legion pasaron 261 pruebas nativas con dos omitidas y 46 PE. `hdr12` ejecutó 75.444 instrucciones en Adreno y comprobó 3.072 valores de píxel. En esta ronda se separaron de nuevo los tiempos del lanzador y Black.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 16,574 s | 0,979 s | Rechazo de ID3D12Device5 seguido de una excepción de WIL. |
| Hades II | 13,147 s | 17,112 s | Superó la superficie de color de 16 bits. Alcanzó 9.085.689.497 instrucciones y agotó la cuota de archivos virtuales al repetir advertencias de muestreo. |
| Castlevania | 13,114 s | 12,613 s | Pasó la captura de pila y lanzó una excepción de IL2CPP. |

En la prueba posterior de Ghost pasaron 12 PE, incluida la consulta de las versiones de dispositivo. ID3D12Device5 devolvió éxito en el juego, que creó una lista y recibió un rechazo al solicitar ID3D12GraphicsCommandList4. Se verificaron las cuatro restauraciones y el regreso a IDLE.

### Primer recorrido con las listas de comandos ampliadas

Con `511e398` pasaron 266 pruebas de Android, con dos omitidas, y los 50 PE seleccionados. Las opciones de los tres juegos se restauraron y se comprobó IDLE. El ciclo en segundo plano duró 140,148 s incluidos arranques de Steam y retornos al menú.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 16,199 s | 0,966 s | Las consultas a ID3D12Device5 y a ID3D12GraphicsCommandList4 devolvieron éxito. Llegó a DeviceIoControl desde DirectStorage. |
| Hades II | 13,064 s | 18,317 s | Superó el límite de consola y alcanzó 9.503.740.500 instrucciones. Faltaba el formato %g en __stdio_common_vsprintf. |
| Castlevania | 13,194 s | 12,609 s | Se identificó la excepción Il2CppExceptionWrapper y se confirmó en la pila la presencia de dos marcos con el mismo manejador de C++ antes de volver a UnityPlayer. |

Con una copia validada por `tools/check-staged --keep`, `tools/legion-cycle "$SERIAL" ghost hades castle --preflight iocp,printf,exception4,exception4-bad --wait-idle` usa una sola reserva para las pruebas de Android, los PE ya compilados y los juegos. Una prueba fallida corta el ciclo antes de iniciar Steam. `--wait-idle` espera el cierre automático sin cambiar el ajuste de retorno. `--profile` habilita los contadores de traducción y debe medirse por separado. El registro se conserva en la ruta física de `.local/cycles` incluso al descartar la copia.

### Recorrido con excepciones de C++ y control de archivo

Con `000a2cd` pasaron 278 pruebas en la Legion, con dos omitidas. Pasaron los 53 PE seleccionados en 3,635 s usando una transferencia y una sesión de consola por grupo. El grupo anterior de 50 PE tardó 9,904 s con transferencias individuales. Las dos listas son distintas. Se comprobaron las tres restauraciones de Steam y el cierre automático antes de soltar la reserva.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 17,004 s | 0,880 s | Superó DeviceIoControl y encontró la instrucción POPCNT con origen y destino RDX. |
| Castlevania | 12,797 s | 12,163 s | Ejecutó dos limpiezas, dos capturas y sus continuaciones en GameAssembly. La tercera excepción llegó a un registro de función que remite a otro registro. |
| Hades II | 13,007 s | 19,959 s | Superó %g y alcanzó 10.222.845.046 instrucciones. Tras una escritura fallida solicitó strerror. |

En el recorrido de Hades II la selección de muestras vuelve a dividir el valor inicial cuando se rechaza también el primer intento reducido. Para comprobar opciones de arranque aisladas, `tools/legion-cycle` acepta `--game-args 'hades=/MSAA=false'`. El texto se entrega en la línea de comandos del invitado sólo para esa ejecución. La próxima prueba tiene que verificar su efecto en las consultas de calidad y el avance del juego.

### Primera creación de LaunchScreen en Hades II

En `134f61a` pasaron 283 pruebas de Android con dos omitidas y 55 PE en 3,847 s. Se confirmaron las tres restauraciones de las opciones de lanzamiento y el estado IDLE. Ninguno de estos puntos de arranque confirma aún una imagen correcta o una partida.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Hades II | 12,929 s | 16,366 s | Con `--game-args 'hades=/MSAA=false'` consultó una muestra, leyó datos del juego, ajustó la ventana a 1920 × 1080 y creó LaunchScreen. Falló una carga diferida. |
| Ghost of Tsushima | 16,099 s | 0,973 s | Ejecutó POPCNT y creó la cadena de presentación Vulkan fuera de pantalla. Una creación de búfer falló antes de consultar su dirección de GPU. |
| Castlevania | 12,755 s | 18,440 s | Completó las tres capturas de C++ y sus continuaciones. Ejecutó 9.913.167.070 instrucciones antes de encontrar ROUNDSS. |

Una repetición de Hades II con `--profile` identificó la solicitud tardía de steam_api64.dll tras confirmar la sesión. Dos llamadas a strpbrk explicaron 177.476 de las 386.508 invalidaciones por importación. Se registraron 503.700 recompilaciones entre 550.339 bloques compilados. Se confirmó el retorno a IDLE.

### Arranque con carga diferida de Steam

Con `3aeec6e` pasaron los 58 PE de la Legion en 3,503 s. El ciclo de 154,017 s incluyó los tres lanzamientos, las restauraciones y el retorno a IDLE. Ningún juego alcanzó su primera presentación.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Hades II | 12,835 s | 14,251 s | Con `/MSAA=false` superó la carga diferida de Steam y solicitó la interfaz de la línea de tiempo v004. |
| Ghost of Tsushima | 16,053 s | 1,007 s | Creó y mapeó los búferes de subida de 8 MiB. Falló la creación de una vista de recurso de shader. |
| Castlevania | 12,962 s | 12,327 s | Retrocedió en el arranque cuando GetProcAddress ofreció UnityPluginLoad en steam_api64.dll. Se necesita comprobar que Unity ignore la DLL como complemento y continúe con IL2CPP. |

### Presión de la caché y peticiones de Steam

En la Legion se alternaron `f9756d4` y `08bc63f` con el mismo `jitset.exe`. Nueve pares tras dos de calentamiento devolvieron `0x12000`, 221.211 instrucciones y cero importaciones. La mediana del tiempo interno de Black pasó de 334,831 a 51,455 ms. Las compilaciones bajaron de 73.741 a 6.147 y los retornos al despachador de 73.741 a 66.010. Se retiraron ambas copias temporales. Este ensayo de CPU no mide cuadros por segundo.

Con `08bc63f` pasaron 292 pruebas nativas de Android con dos omitidas y los 61 PE seleccionados en 3,919 s. Se usó `--profile` en los tres juegos con presentación fuera de pantalla. Cada fila incluye el tamaño de las páginas activas de traducción al terminar. Los contadores de recompilación no descartaron muestras. Se confirmaron las tres restauraciones de Steam y el estado IDLE.

| Juego | Lanzador | Black | Compilaciones | Recompilaciones | Páginas activas | Último punto observado |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Castlevania | 12,914 s | 17,796 s | 143.430 | 22.260 | 41.893.888 B | Unity ignoró la entrada ausente. Completó las tres capturas en IL2CPP y creó la cadena de D3D11 a 1920 × 1080. Se rechazó MUL en un shader DXBC. |
| Ghost of Tsushima | 16,486 s | 1,024 s | 124.709 | 5.819 | 12.582.912 B | Superó la vista RAW y llegó a la creación de vistas de constantes. |
| Hades II | 12,722 s | 13,625 s | 49.309 | 2.378 | 12.582.912 B | Con `/MSAA=false` conectó Steam Timeline v004 y solicitó SteamUtils011. |

La ejecución anterior de Hades II con perfilado registró 503.700 recompilaciones y 386.508 invalidaciones al llamar a importaciones. Aquí se observaron 2.378 y 208.350 respectivamente. Cambiaron la caché, las búsquedas de cadenas, el manejo de Steam y el punto de parada. La comparación aislada de la caché usa el PE sintético. Ninguno de los tres juegos registró una presentación.

### Recorrido sin perfilado con SteamUtils011

Con `7b31c51` pasaron 293 pruebas de Android con dos omitidas. Los 13 PE seleccionados pasaron en 1,722 s. El ciclo completo tomó 155,706 s y se confirmaron las tres restauraciones y el retorno a IDLE. Ninguno de los tres juegos llegó a presentar un cuadro.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Castlevania | 13,091 s | 17,056 s | Superó el rechazo de MUL. Una firma DXBC solicitó un valor de sistema aún sin identificar. |
| Hades II | 13,226 s | 13,288 s | Con `/MSAA=false` conectó SteamUtils011 y entró en la preparación de un dibujo de Direct3D 12. El enlace de recursos de Vulkan falló con código −3. |
| Ghost of Tsushima | 16,148 s | 0,960 s | Superó las vistas de constantes. El siguiente llamador pidió la posición 41 del dispositivo, CreateCommandSignature, con una operación DRAW. |

### Primeras presentaciones fuera de pantalla en Hades II

En `7265cee` se usó un límite de 2.400 millones de despachos sin perfilado. Pasaron 295 pruebas nativas con dos omitidas y 74 PE en la Legion. El ciclo duró 183,422 s. Steam confirmó las tres restauraciones y DroidDeck volvió a IDLE.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Hades II | 13,321 s | 33,305 s | Con `/MSAA=false` llegó a 2.048 llamadas a Present confirmadas en Vulkan a 1920 × 1080 con tres búferes. Alcanzó el límite de despachos tras 17.378.917.839 instrucciones traducidas. |
| Castlevania | 14,706 s | 17,513 s | Se recuperó el shader de píxeles que fallaba en la declaración de un temporal indexable, código DXBC 105. |
| Ghost of Tsushima | 16,528 s | 1,153 s | Pasó la creación de la firma de comando y terminó leyendo un puntero nulo al consultar la descripción de un recurso. |

Las presentaciones se registran en potencias de dos. Este dato no establece cuántos cuadros distintos se dibujaron ni la velocidad de juego. En una prueba aparte con la misma revisión, la APK de DroidDeck Black autorizó la pantalla para Hades II. La ruta remota rechazó una textura con formato DXGI 97 antes de presentar. Se restauraron las opciones de inicio y se confirmó IDLE.

Para inspeccionar el contenido fuera de pantalla, ejecutar `BLACK_TEST_FRAMES=1 tools/legion-cycle "$SERIAL" hades --game-args hades=/MSAA=false --wait-idle` con el mismo entorno de Steam. La captura es opcional. Se muestrean las potencias de dos de 1 a 64 y los cuadros 512, 2048, 4096, 6144, 7168 y 8192 cuando la GPU confirma la finalización. Si el programa se corta antes del aviso puede faltar la última imagen. Sólo se guardan las muestras disponibles en un directorio privado nuevo bajo `.local/frames/`, en PPM RGB de 320 × 180. No usar una ejecución con capturas para medir rendimiento.

### Diagnóstico de memoria gráfica

Con `8198d22` pasaron las 22 pruebas PE, incluidas `indexed_ps` y `fetch_ps`. Hades II recibió E_INVALIDARG al crear heaps de texturas de 4 MiB, alineación de 4 MiB y flags 0x44. Siguió hasta alcanzar el límite de 2.400 millones de despachos con al menos 2.048 presentaciones. El envío de las muestras al host falló. En Ghost se reprodujo el rechazo del heap 0x84 de 0x7f0000 bytes. La colocación de una superficie RGBA8 de 1920 × 1080 en el heap nulo devolvió E_INVALIDARG antes del fallo al consultar el recurso. Se confirmaron la restauración de ambas opciones y el cierre en IDLE.

Con `BLACK_GUEST_DEBUG=1`, las líneas `compat XInput read` corresponden a llamadas del programa invitado. Se distinguen desconexión, cambio de paquete y botones leídos, con un límite de ocho cambios por mando. La lectura por sí sola no demuestra una reacción visible.

Para usar la pantalla, compilar con `BLACK_PROBE_D3D12=1 android/build --lab` e instalar la APK de laboratorio de DroidDeck Black en su paquete separado. `tools/legion-cycle SERIAL hades --display --wait-idle --game-args hades=/MSAA=false` comprueba la APK antes de abrir Steam y lleva DroidDeck Black al frente al recibir una oferta de pantalla. La autorización sigue siendo por ejecución. El comando no instala APK ni guarda imágenes de la pantalla.

### Imagen de carga de Hades II en la Legion

Con `5c5b35f` pasaron 298 pruebas nativas con dos omitidas y los 80 programas PE seleccionados en la Legion. El ciclo completo tomó 187,226 s. Se restauraron las opciones de los tres títulos y se confirmó IDLE.

| Juego | Lanzador | Black | Último punto observado |
| --- | ---: | ---: | --- |
| Castlevania | 13,980 s | 17,596 s | Superó el shader de píxeles anterior. El segundo shader recuperado usa salidas enteras del vertex shader e índices relativos de constantes. XInput consultó los cuatro mandos y recibió desconexión en esta ruta fuera de pantalla. |
| Ghost of Tsushima | 16,683 s | 0,989 s | Superó CreateHeap, CreatePlacedResource y GetDesc. Llegó a SetResidencyPriority. |
| Hades II | 13,916 s | 34,051 s | Con `/MSAA=false` y 2.400 millones de despachos se recuperaron cuatro muestras de la imagen de Vulkan a 1920 × 1080. |

Las muestras 1 y 64 eran negras. Las 512 y 2.048 mostraron el logotipo de Supergiant Games con diferencias en la barra de carga. Se observaron cinco órdenes de dibujo en superficies intermedias y una en el destino final en cada una de estas dos muestras. Son imágenes generadas fuera de pantalla por la Adreno. No se llegó al menú ni se midió una partida. En el ensayo separado de pantalla se superó el rechazo de BC7 y el receptor se desconectó durante la carga tras unos cinco segundos sin recibir órdenes.

### Primera imagen real de Hades II en el panel de la Legion

La compilación `d5406ea` conserva los límites para establecer la conexión y recibir mensajes parciales. El receptor autenticado permite una pausa de hasta 30 s antes del primer byte de una orden nueva. En la ejecución previa se perdía la conexión durante la carga inicial.

En el paquete separado DroidDeck Black, con `/MSAA=false`, el panel mostró la pantalla de Supergiant Games y el avance de la barra de carga. La ventana flotante de Steam tapaba parte de la imagen. Las capturas completas y el registro se conservaron sólo en la Mac, fuera de Git. El componente de presentación de Android registró 1.959 cuadros a 1920 × 1080. El intervalo mediano entre cuadros fue 12,25 ms y el percentil 95 fue 18,25 ms. Es una medición de la pantalla de carga. Faltan menú, controles y rendimiento en partida.

Se alcanzó el límite de 40 s impuesto por el ensayo, con salida 124 y desconexión al terminar el proceso. Se confirmó la restauración de la opción de Steam y la vuelta a IDLE. Para ensayos prolongados se puede usar `tools/legion-cycle SERIAL hades --seconds 120 --game-args hades=/MSAA=false --wait-idle` y aumentar también `BLACK_MAX_BLOCKS`. El límite de la ejecución individual usa `BLACK_TEST_SECONDS`. El intervalo válido es de 1 a 1.800 s, con 40 s por defecto. La espera se divide en consultas de hasta 600 s y la aplicación invitada se inicia una sola vez. El bucle incremental mantiene su propio límite de 25 s. Una salida por tiempo interrumpe la secuencia de juegos. Con `--wait-idle` y restauración confirmada se espera el retorno a IDLE antes de liberar el bloqueo.

Las capturas opcionales fuera de pantalla incluyen ahora los cuadros 4.096 y 8.192, además de los cuatro anteriores.

### Carga prolongada y recursos de GPU

En la Legion con `4c17713` y `/MSAA=false`, la muestra 4.096 de Hades II mostró la barra de carga cerca de la mitad. A los 46,49 s de Black, con 3.087.403.589 despachos, falló la creación de una textura 3D BGRA de 32 × 32 × 32. Ghost solicitó profundidad y stencil a 1920 × 1080 tras superar la prioridad de residencia. El tercer shader recuperado de Castlevania usó `sample_b`.

Las pruebas específicas son `volume12` para creación, vistas y copia de ida y vuelta de 32.768 texeles con filas alineadas, `depth12-s8` y `depth12-s8-read` para profundidad, y `samplemodes11` para sesgo de mip y gradientes. La copia de volúmenes de un mip queda en el dispositivo Vulkan local. Quedan pendientes el muestreo 3D del shader de D3D12, las comparaciones de stencil y el envío de esos formatos al receptor de pantalla.

Con `BLACK_LOAD_STATS=1`, el registro privado incluye despachos por hilo, cambios de contexto y lecturas de archivos instalados mediante ReadFile y fread. Excluye páginas mapeadas. Se toma una muestra al cambiar de hilo o terminar, con informe inicial a los 2²⁸ despachos y luego cada 2³⁰. El grupo 0 reúne los identificadores mayores que 64. Para comparar el costo de los trabajadores se puede limitar el número de procesadores que ve el invitado con `BLACK_PROCESSORS` de 1 a 64.

### Captura de varios shaders de Direct3D 11

Para investigar Castlevania fuera de pantalla, `BLACK_TEST_SHADER_BATCH=1 tools/legion-cycle "$SERIAL" castle --wait-idle` pide a Black devolver `E_NOTIMPL` y una salida nula al rechazar un shader DXBC identificable. Esto permite recuperar más de un ejemplo si el motor continúa tras el error. El informe marcado `diagnostic_shader11` sólo sirve para investigar el compilador. La ejecución normal conserva la parada ante el primer rechazo.

Cada arranque admite 32 intentos, 16 shaders distintos y 128 KiB. Los archivos se validan antes de escribirlos en `.local/shaders11`. Para reproducir el conjunto en la Mac se usa `tools/check-embedded-shaders --shader11`. Las pruebas en pantalla, el bucle interactivo y los otros juegos del ciclo quedan fuera de este modo.

### Perfiles de carga en la Legion

En `4ecfeb5` los tres juegos superaron sus fallos anteriores. Castlevania llegó a un shader con semánticas empaquetadas. Ghost solicitó `CreateQueryHeap`. Hades II superó el volumen de 32³ y solicitó una textura 2D BC7 de 512 × 512 y seis niveles de detalle.

En Hades II se midió el tiempo hasta ese primer rechazo BC7, con el mismo ejecutable de Black, `/MSAA=false`, capturas fuera de pantalla y estadísticas de carga. Con el recuento predeterminado fueron 45,96 s y 1.189.098 cambios de hilo. Con `BLACK_PROCESSORS=2` fueron 36,00 s y 599.744 cambios. El segundo alcanzó la solicitud con menos datos leídos y un avance distinto de la barra en el cuadro 4.096. Una muestra por configuración no permite atribuir esa diferencia a la carga completa. El valor predeterminado se mantiene. La opción temporal `--processors hades=2` de `tools/legion-cycle` aplica el límite sólo a ese juego.

La primera captura de diagnóstico de Castlevania en `a38c300` reunió el cuarto y quinto shaders en un solo arranque. Se recibieron diez rechazos del primero y uno del segundo. Al llamar a `CreateInputLayout` con una firma de entrada aislada, se pidió incorrectamente la firma de salida.

La prueba `mips12` compara 87.360 palabras en seis niveles de BC7, con carga en orden inverso y lectura en orden ascendente. `bc7_12-mip` selecciona el tercer nivel en vistas lineal y sRGB y comprueba 4.096 píxeles. `samplevolume12` verifica muestreo 3D de dos planos. El envío de estos recursos a otro proceso sigue pendiente. Las reservas de consultas de oclusión y tiempo se hacen en Vulkan local. Queda pendiente ejecutar y resolver las consultas.

### Texturas en el receptor de DroidDeck Black

En la Legion pasaron 31 pruebas con `7d806c4`. Ghost creó un grupo Vulkan de cuatro consultas de tiempo y se detuvo en `pushfq`. Castlevania superó los cinco shaders recuperados y llegó al recuento de elementos de entrada. Hades II superó los seis niveles BC7 y pidió una textura BGRA de una dimensión y 512 texeles como destino de renderizado. Había leído 6.650.948.410 bytes en 48,82 s de ejecución de Black fuera de pantalla. Se restauraron las tres opciones de lanzamiento y se comprobó el estado IDLE.

La orden de pantalla `EXTENDED_TEXTURE` envía un volumen RGBA/BGRA o una cadena 2D completa por recurso y versión. Cada nivel empieza en un múltiplo de cuatro bytes, sin relleno al final del último. El receptor valida dimensión, formato, tamaño, presupuesto y orden antes de poner los datos a disposición del shader. La descarga directa de esas texturas sigue desactivada. En Mac, `tools/check-display12` comprueba dos rutas mediante la lectura y la captura de la imagen final. `samplevolume12-lab` usa una sola carga de 1.024 bytes y `bc7_12-mip-lab` una de 2.688. Cada imagen tiene 4.096 píxeles.

### Pruebas de entrada y de estado de CPU

`layout11-extra` intercala un color que el shader no consume entre la posición y la coordenada de textura. También declara una normal en otro flujo sin búfer. Se comprueba la imagen final con los desplazamientos automáticos. `layout11-missing` exige un rechazo que identifique la coordenada de textura ausente. La comprobación de entradas de D3D12 sigue exigiendo el mismo número de elementos.

`line12` verifica 1.536 texeles de dos recursos de una dimensión, con reserva directa y en un heap, vistas de renderizado y copias en ambas direcciones. `line12-rtv` y `line12-srv` rechazan vistas de dos dimensiones sobre estos recursos.

El traductor guarda el byte del resultado y el XOR de los operandos en la misma posición de estado para recuperar paridad y acarreo auxiliar sin reconstruir todas las banderas en cada operación. Las pruebas de `pushfq` y `popfq` recorren las 512 combinaciones de las nueve banderas admitidas, aritmética con y sin acarreo y copias superpuestas en ambos sentidos. La activación de paso a paso o comprobación de alineación se rechaza explícitamente.

### Muestreo 1D de Direct3D 12

En el renderizado local los shaders gráficos DXBC pueden leer una textura 1D en el centro de una fila de Vulkan, con derivada vertical nula. `sampleline12` y `sampleline12-grad` comprueban 4.096 píxeles por prueba con vistas lineales y sRGB. La segunda selecciona el segundo mip de tres. Otras dos pruebas rechazan intercambios entre texturas 1D y texturas 2D de una fila. El envío 1D al receptor, las vistas de matrices, los destinos con varios mips, el acceso por índice, DXIL y cómputo quedan pendientes.

### Atributos de 16 bits y marcas de tiempo

`layout11-half` y `layout11-normalized` usan vértices de 12 bytes con posición de cuatro componentes y coordenadas de textura de dos. Vulkan interpreta los datos en coma flotante de 16 bits o normalizados con signo para la posición y sin signo para la textura. Se verifica la capacidad de lectura de vértices de cada formato al crear el primer pipeline que lo usa.

`query12-ticks` registra tres marcas de tiempo de GPU y reutiliza la última posición. Compara los resultados en un recurso de lectura y en uno de memoria local a través de tres entregas. El último grupo se libera antes de la señal de finalización. Android usa la copia de resultados de Vulkan en el mismo lote. En la Mac, MoltenVK devolvía la marca anterior al reutilizar el índice, así que se termina el lote de escritura antes de resolver. Las pruebas de error incluyen huecos sin escritura, desalineación, límites y referencias caducadas. Las consultas de oclusión, las listas de copia y la presentación remota no ejecutan estas operaciones.

### Muestreo 1D en DroidDeck Black

El emisor y el receptor distinguen las texturas 1D RGBA8 y BGRA8 de una textura 2D de una fila mediante un bit del código de operación. Deben actualizarse ambos. En la Mac, `tools/check-display12` comprueba la carga de 128 bytes, otra de 448 con mipmaps, ambos cruces de dimensión inválidos y el uso de un destino de renderizado de 512 × 1. Este último se borra, se dibuja con recorte y se muestrea en una superficie de 512 × 16. Se revisan 8.192 píxeles del receptor y se exige que el invitado no suba texturas ni lea los píxeles de vuelta.

### Arranques en la Legion con d9b1860

Pasaron 311 pruebas unitarias de Android con dos omitidas y 49 PE, incluidos los timestamps, las lecturas de vértices de 16 bits y las texturas 1D. La preparación de los PE en la tablet duró 21,40 s. Se restauraron las opciones de lanzamiento de los tres juegos y se verificó IDLE.

| Juego | Lanzador | Black fuera de pantalla | Primera parada |
| --- | ---: | ---: | --- |
| Ghost | 16,24 s | 1,11 s | Superó `pushfq`. El desplazamiento de EDX por CL se decodifica como `Sal_rm32_CL`. |
| Castlevania | 12,59 s | 17,71 s | Superó `CreateInputLayout`. Unity llamó al método 21 de ID3D11Device, `CreateDepthStencilState`. |
| Hades II con `/MSAA=false` | 14,60 s | 53,45 s | Superó la textura 1D. Leyó 6.674.237.455 bytes antes de llamar a `ldexp`. |

La medición en pantalla usó `29d6b1f` con el cambio de escala binaria de la CRT y el mismo argumento temporal de Hades II. DroidDeck Black registró 6.323 cuadros de carga a 1920 × 1080, con mediana de 12,25 ms y percentil 95 de 18,25 ms. La barra seguía avanzando en la última captura. Se superponía la ventana flotante de Steam. El límite de 94 segundos interrumpió el canal (salida 124), sin un diagnóstico nuevo del traductor. La última muestra del invitado fue a 86,41 s. No se validaron el menú, la entrada ni una partida. Se comprobó la restauración de opciones y el regreso a IDLE.

`flags-math` usa la codificación alternativa de desplazamiento, comprueba el acarreo y llama a `ldexp` desde la biblioteca de matemáticas de la CRT. `depth11-state` comprueba tres imágenes de 64 × 64 con cambios de prueba, escritura de profundidad y orientación de caras. `rasterdraw11` compara dos imágenes de 128 × 96 con descarte de caras y cambio del sentido de giro, también en el receptor de la Mac. La profundidad de D3D11 sigue limitada a la ruta local. Se rechazan el stencil activo, el recorte rectangular activo, el dibujo en alambre, el sesgo de profundidad y la desactivación del recorte por profundidad.

### Recorte y profundidad de Direct3D 11 entre procesos

`scissor11` verifica 24.576 píxeles con cambios de rectángulo y restauración. Se usa el primer rectángulo para el único viewport activo. La selección de pipeline se conserva al cambiar el recorte. La ruta de pantalla ya permite asociar un destino de profundidad D32S8 de una capa, nivel y muestra. `depth11` y `depth11-state` comprueban 20.480 píxeles en total. Siguen pendientes las superficies auxiliares de color en el receptor y la prueba de stencil al dibujar.

La prueba x64 `flags-math` comprueba también las salidas por puntero de `frexp` y `modf` junto con el resultado en XMM0. Las escrituras sobre memoria observada por el traductor se tienen en cuenta al validar las traducciones en caché.

### Del estado de profundidad a la prueba de esténcil

En `8d6c15b` pasaron 323 pruebas de Rust y 57 ejecutables x64 en la Legion. En el ciclo sin pantalla se restauraron las opciones de Steam para los tres juegos y se confirmó IDLE.

| Juego | Lanzador | Black | Última operación observada |
| --- | ---: | ---: | --- |
| Ghost | 16,64 s | 1,11 s | Superó el desplazamiento y llamó a `PathCombineA`. |
| Castlevania | 13,46 s | 17,85 s | Configuró profundidad y solicitó un dibujo indexado con esténcil. |
| Hades II con `/MSAA=false` | 14,29 s | 52,46 s | Superó `ldexp` y llamó a `HeapCreate` al abrir el vídeo con Bink. El cuadro 4096 mostraba la carga de Supergiant. |

Hades II leyó 6.674.249.295 bytes con 1.545.465 cambios de hilo. Al activar `BLACK_LOAD_STATS=1`, la línea `compat load_schedule` separa los cambios efectivos por vencimiento del turno o aviso de reactivación, PAUSE, cesión explícita, espera y salida. `lt64` cuenta turnos de menos de 64 bloques. `publish_us` mide el tiempo acumulado dentro de la presentación D3D12, incluido el acuse del receptor si lo hay. Se excluyen el resto del trabajo gráfico y la presentación física posterior.

`stencil11` reproduce el rechazo de ese dibujo de Unity. En la Mac se validaron 36.864 píxeles por ruta, con cambios de referencia, máscaras y operación según la cara. La clave de Vulkan incluye las operaciones y comparaciones. Las máscaras y la referencia son dinámicas. Siguen pendientes los destinos auxiliares de color en el receptor y la verificación visual de una partida.

### Primera presentación de Castlevania

Con `15805c2` la Legion completó 329 pruebas de Rust y 20 ejecutables x64. `rotate` produjo el resultado previsto en 26.995 µs con 240.002 cambios de hilo. Es una pasada sin comparación de referencia en la tablet.

| Juego | Lanzador | Black | Última operación observada |
| --- | ---: | ---: | --- |
| Ghost | 16,71 s | 1,08 s | Superó `PathCombineA` y se detuvo en `LAHF`. |
| Castlevania | 13,13 s | 20,34 s | Superó el esténcil y ejecutó un `Present` de D3D11 fuera de pantalla. La segunda etapa se detuvo en `Map` de geometría. |

Se restauraron ambas opciones y se comprobó IDLE. En esa versión las capturas sólo incluían D3D12. Falta verificar el contenido de la primera presentación y la respuesta al mando. La captura opcional de D3D11 usa el mismo formato RGB y los mismos números de cuadro que la de D3D12. Las copias ocurren antes de rotar la imagen de la cadena y se leen cuando se completa la entrega Vulkan.

En la Mac se reprodujo el rechazo de `Map`. El registro de la Legion no incluía el modo de esa llamada. Se agregaron el diagnóstico del modo y las escrituras parciales de vértices e índices. El receptor admite también un destino de color RGBA8 adicional con formato 27, 28 o 29, una capa, un nivel y una muestra.

### Tres arranques con `2e9589a`

Pasaron 338 pruebas del núcleo y 25 programas x64 en la Legion. Se recuperaron las opciones de Steam de los tres juegos y quedó IDLE.

| Juego | Lanzador | Black | Observación fuera de pantalla |
| --- | ---: | ---: | --- |
| Ghost | 16,97 s | 1,10 s | Pasó `LAHF` y se detuvo en `GetFileTitleA`. La prueba `paths` ahora incluye ambas variantes de la API. |
| Castlevania | 14,58 s | 137,66 s | Superó `Map` con `WRITE_NO_OVERWRITE`. Al menos ocho presentaciones. El primer cuadro tenía 32 píxeles de 57.600 distintos de negro. Alcanzó el límite de 11.000 millones de bloques con una excepción recurrente en la creación del renderizador de Unity. |
| Hades II con `/MSAA=false` | 14,69 s | 52,84 s | 6788 presentaciones. Se veía la carga de Supergiant en el cuadro 4096. Falló una textura R8 sin tipo de 1472 × 960, con acceso simultáneo y estado inicial de destino de copia. |

Con `BLACK_LOAD_STATS=1`, las ventanas incluyen el total de presentaciones D3D11 y tiempo de publicación. Las primeras 16 y las potencias de dos incluyen la marca temporal. Con `BLACK_GUEST_DEBUG=1` las primeras seis excepciones C++ manejadas incluyen la pila al lanzar y, si los metadatos IL2CPP son reconocibles, la clase gestionada. Este diagnóstico no guarda el mensaje de la excepción.

El comparador `tools/compare-probes --serial "$SERIAL" --baseline RUTA_A --current RUTA_B --samples 21 target/rotate.exe` usa el bloqueo de la tablet y requiere IDLE. Alterna los binarios, descarta dos pares de calentamiento y exige el mismo resultado, número de instrucciones e importaciones en todas las rondas. Para 240.002 cambios de hilo de `bd67f01` a `15805c2`, dos series de 21 pares dieron medianas de 51.320 a 30.930 µs y de 69.037 a 32.182 µs. El coste de esta prueba varía con la frecuencia y la temperatura. Falta medir la repercusión en partida.

### Diagnóstico en `fa7d9a8`

En la Legion pasaron 342 pruebas del núcleo y 25 ejecutables x64. En 21 pares intercalados con el mismo árbol sin la optimización de importaciones ni temporizadores, las medianas de las 120.000 llamadas de `import-section` bajaron de 58.771 a 49.668 µs. En `import-static` pasaron de 50.117 a 42.782 µs y en `import-dynamic` de 50.388 a 43.465 µs. Los resultados, instrucciones y despachos se conservaron.

Ghost mostró que faltaba el runtime de PlayStation, tras 16,48 s de lanzador y 1,15 s de Black. Se puede proporcionar un directorio privado de bibliotecas redistribuibles instaladas por el juego mediante `BLACK_TEST_PROGRAM_DATA` para una ejecución de Steam o `BLACK_PROGRAM_DATA` en la Mac. El primero requiere una ruta absoluta y sólo transfiere DLL a una carpeta efímera bajo el directorio de prueba. Se conserva la jerarquía relativa a ProgramData. No se lee el perfil de usuario. En Mac un PE privado comprobó la enumeración del directorio del SDK, la carga de la DLL original, dos exportaciones y la descarga después de implementar `rand_s`.

Castlevania hizo siete presentaciones en 39,45 s de Black. Las capturas 1, 2 y 4 seguían casi negras. La cuarta excepción se originó en la validación de la textura del atlas de reflejos de Unity. La revisión siguiente admite RGBA16_FLOAT en D3D11 con comprobación de soporte Vulkan. `hdr11` comprueba 4608 píxeles en la Mac, localmente y entre procesos. `shaderbuffer11` cubre almacenamiento de búferes RAW, estructurados e indirectos y sus vistas. El acceso desde shaders, cómputo y copia GPU de esos búferes queda pendiente.

Hades II mostró la carga de Supergiant en DroidDeck Black a 1920 × 1080 con `/MSAA=false`. Se detuvo al importar `strftime` con 3908 cuadros y 144,17 s de ejecución de Black. Mediana de 30,25 ms y percentil 95 de 32,00 ms durante la carga. La publicación acumuló 23,80 s. La causa de la diferencia con los 12,25 ms de una prueba anterior sigue sin aislarse. Se restauraron las opciones de los tres juegos y se verificó IDLE.

### Detección de bibliotecas en ProgramData

En `9253895` pasaron las pruebas del núcleo y 12 ejecutables x64 en la Legion, incluidas las lecturas de HDR y la creación de vistas de búfer. Con las bibliotecas originales del instalador incluido con el juego montadas en modo de lectura, Ghost avanzó desde la advertencia de runtime ausente hasta `FindFirstFileW` y `__stdio_common_vswscanf`. El lanzador tardó 16,59 s y Black 0,91 s. No se ha confirmado la inicialización del SDK. Se restauraron las opciones y se verificó IDLE.

Para repetirlo se usa `BLACK_TEST_PROGRAM_DATA` con la ruta absoluta a la copia privada de las DLL, organizada como en ProgramData. Ejecutar ese juego por separado para limitar el montaje a su invitado. El directorio temporal se elimina al terminar y los archivos de Steam permanecen intactos.

### Tres arranques en `fb86a56`

Pasaron 354 pruebas Rust y 11 programas x64 en la Lenovo. Se restauraron las opciones de inicio y se confirmó IDLE en cada ciclo. Son mediciones de arranque con salida fuera de pantalla.

| Juego | Lanzador | Black | Resultado |
| --- | ---: | ---: | --- |
| Ghost | 16,37 s | 1,11 s | Pasó el análisis de versión. Se detuvo en `mov ecx,fs`. |
| Hades II con `/MSAA=false` | 15,05 s | 50,56 s | 6.723 presentaciones. Se superó `strftime`. El cuadro 6.144 aún mostraba la carga. Falló la traducción de un par nuevo de shaders DXIL. |
| Castlevania | 14,50 s | 81,72 s | 15.863 presentaciones en 3.550 millones de bloques. La cuarta excepción dejó de repetirse. Los cuadros muestreados hasta el 8.192 siguen mostrando sólo un indicador sobre negro. |

Con `tools/compare-probes --serial "$SERIAL"`, la mediana de `import-flush` pasó de 156,60 a 48,83 ms en 21 pares y de 146,59 a 48,78 ms en 35 pares contra `9253895`. `import-static` varió +1,79 % y −6,41 % en esas dos series. Los resultados de los programas y los conteos de instrucciones, llamadas y salidas al host coincidieron. La duración de una presentación sin pantalla no predice la cadencia de una partida.

### Validación en `8eb0d69`

Pasaron 356 pruebas de Rust y 9 PE en la Lenovo, incluidos `segments` y `math66`. Ghost superó la lectura del selector FS y llegó a `version.dll!VerQueryValueA` tras 1,06 s de Black. Hades II superó el par anterior de shaders, presentó la pantalla de carga y se detuvo al pedir la operación de saturación en otro shader de píxeles a los 50,36 s de Black. Ambos ciclos restauraron las opciones y terminaron en IDLE.

### Carga con `ffddf6c`

En la Legion pasaron las pruebas ARM64 y los ocho PE de control. En Castlevania se completó la inicialización de Steam y quedó una excepción atrapada por IL2CPP en el trayecto hacia la entrega manual de eventos. En 90,73 s de ejecución se contaron 19.661 presentaciones sin pantalla. Las capturas siguieron casi negras. Hades II superó la operación de saturación. Al último corte de estadísticas, a los 79,32 s de ejecución, se contaban 6.958 presentaciones sin pantalla y 6.698.369.743 bytes leídos. En la captura 6.144 seguía la carga y se agotó el límite de 98 s. En los dos casos se restauraron las opciones de Steam y se verificó IDLE.

La captura opcional añade muestras en 6.912, 10.240, 12.288 y 16.384 para distinguir avances de carga y pantallas estáticas en sesiones largas. El tiempo total de cada ciclo incluye preparación y cierre. Los conteos anteriores no miden FPS de una partida.

### Ghost en `327adaa`

En la Lenovo se completaron 366 pruebas Rust (dos omitidas) y siete PE, incluidos `loops66` y `half66`. Ghost superó la consulta de versión. Se midieron 18,01 s de preparación y 1,01 s en Black hasta una multiplicación de un operando de 8 bits. El tramo alcanzado pasó de 181 a 182 instrucciones emitidas sobre 182 en la Mac tras cubrir esa forma. La medición de cobertura termina en una transferencia indirecta.

Se amplió la emisión de [MUL](https://www.felixcloutier.com/x86/mul) e [IMUL](https://www.felixcloutier.com/x86/imul) de un operando. El producto de dos bytes va en AX y el de dos palabras en DX y AX, preservando el resto de los registros. Para 32 bits se utiliza la multiplicación larga de ARM64. La comparación con extensión incorporada comprueba desbordamiento y acarreo. El PE `flags-math` verificó en la Mac el registro extendido R9B, AH, el operando de memoria de 16 bits y las dos banderas.

### Castlevania en `dbcba64`

Pasaron 373 pruebas Rust en la Legion (dos omitidas) y cuatro PE, con la inicialización del cliente de Steam confirmada. El siguiente símbolo solicitado fue `SteamAPI_SteamApps_v008`. La resolución falló antes de la excepción de IL2CPP. Se observaron 19.554 presentaciones sin pantalla en 94,87 s del invitado. La muestra 16.384 tenía 31 píxeles distintos del negro en la reducción a 320 × 180. Steam volvió a IDLE con las opciones restauradas.

Se incorporaron accesos explícitos a interfaces disponibles y consultas de la [API C de Steam](https://github.com/rlabrecque/SteamworksSDK/blob/master/public/steam/steam_api_flat.h), reutilizando el usuario activo. La forma C devuelve el identificador de 64 bits directamente. La llamada a través de la tabla virtual C++ exige escribirlo en el búfer indicado por el llamador. La prueba de ABI verifica los dos caminos y un destino inválido.

### Menú real de Hades II en `dbcba64`

DroidDeck Black mostró el logo de Supergiant, la carga, el título a las 10:50:30 ART y el menú animado con Play, Options y Quit a las 10:50:38. Se utilizó `/MSAA=false`, con presentación de 1920 × 1080 en Adreno. El primer cuadro registrado por la superficie fue a las 10:48:23. El receptor contabilizó 4.609 presentaciones y 19,50 FPS medios hasta el corte de 260 s. Incluye la carga. La mediana fue 30,50 ms y hubo 1.834 muestras en la última franja del histograma, por lo que el percentil 95 queda saturado.

El juego indica audio desactivado y hay una ventana de Steam sobre parte del menú. Las pulsaciones de la cruceta inyectadas desde el mando de Android y un toque en Black no produjeron un cambio de opción visible. No se registraron consultas XInput. El PE importa la API de mandos de SDL2. Se restauró el arranque y se confirmó IDLE. No se verificó una partida.

### Dos arranques con `bb9f955`

Ghost superó la multiplicación de byte y alcanzó `ImageEnumerateCertificates` tras 1,09 s de Black. El lector de [certificados del PE](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format#the-attribute-certificate-table-image-only) trabaja sobre el archivo original sin cambiar la posición de lectura. Las operaciones admiten [filtros e índices](https://learn.microsoft.com/en-us/windows/win32/api/imagehlp/nf-imagehlp-imageenumeratecertificates), [cabeceras](https://learn.microsoft.com/en-us/windows/win32/api/imagehlp/nf-imagehlp-imagegetcertificateheader) y [datos con tamaño verificado](https://learn.microsoft.com/en-us/windows/win32/api/imagehlp/nf-imagehlp-imagegetcertificatedata). Leer la tabla no verifica la firma.

Castlevania conectó SteamApps008, SteamFriends017 y SteamInput006. El siguiente símbolo pendiente fue SteamInventory003. En 92,13 s de ejecución se registraron 19.615 presentaciones sin pantalla, todavía casi negras. Se agregaron accesos a las versiones del [SDK 1.61](https://github.com/rlabrecque/SteamworksSDK/blob/1b9765621f/public/steam/steam_api.json) que se solicitan al cliente de Steam. Cada método necesita su propia traducción. No se implementaron operaciones de modificación del inventario. Los dos ciclos restauraron las opciones de inicio y finalizaron en IDLE.

### Lectura de mando

El receptor devuelve una única muestra adicional al conectar la pantalla para Direct3D 11 y 12. El invitado recibe los cambios de conexión por WM_DEVICECHANGE, además del estado en XInput y de los informes HID. La lectura HID suministra el estado actual incluso con OVERLAPPED, sin cola de cambios ni vibración HID. En el entorno del invitado se puede sobrescribir `SDL_DIRECTINPUT_ENABLED`. El valor predeterminado 0 permite que [SDL2 para Windows](https://github.com/libsdl-org/SDL/blob/SDL2/src/joystick/windows/SDL_windowsjoystick.c) llegue a XInput cuando DirectInput no está disponible. La prueba opcional en Mac es `tools/check-sdl2 /ruta/privada/SDL2.dll`.

Durante una sesión externa la pantalla táctil de Black actúa como mando. La mitad izquierda mueve el stick con centro en el punto medio de esa mitad. La zona derecha inferior pulsa A y la superior pulsa B. Se pueden combinar dos contactos. El mando físico permanece disponible.

### Lanzamiento con mando conectado

Hades II con MSAA desactivado obtuvo una primera lectura correcta del mando mediante XInput en la Legion. Después de 35 presentaciones se detuvo al interpretar un paréntesis tras un signo de porcentaje en la salida de texto de la CRT. Se reprodujo el fallo en la Mac. La prueba de regresión verifica que la puntuación en el formato estándar no avance los argumentos. Falta comprobar la navegación.

Ghost llegó a CryptVerifyMessageSignature tras 1,05 s de ejecución y 17,15 s de lanzamiento. Castlevania pidió SteamNetworkingSockets012 después de resolver inventario. Registró 19.552 presentaciones fuera de pantalla en 90,04 s y 14,19 s de lanzamiento. La captura 16.384 siguió mostrando únicamente un indicador sobre fondo oscuro.

La telemetría de BlackScreen registra intervalos de presentación en ventanas de al menos cinco segundos, con el máximo de cada ventana. El resumen conserva una resolución de 0,25 ms hasta 1.024 ms. Un percentil de −1 señala desborde del histograma. Las mediciones anteriores agrupaban todo lo que superara 31,75 ms en el último intervalo de 32 ms.

### Hades II con navegación real y prueba de AAudio

En 087d84f la Legion mostró el menú animado con MSAA desactivado a 1920×1080. El mando de prueba de Android produjo una pulsación hacia abajo y dos de A. XInput registró 0x2 y 0x1000 con sus liberaciones. Se resaltó Play, se abrieron las partidas y se eligió la primera ranura vacía del almacenamiento temporal. Al cargar la primera escena se interrumpió el hilo 3 en RDSSPQ R10. No hubo control de personaje. Se reprodujo con el PE fxsave, que ahora también verifica que RDSSPD y RDSSPQ con CET inactivo preserven el registro completo y los indicadores.

BlackScreen registró 4.982 presentaciones durante 147,24 s. En el menú hubo ventanas de 5,96 a 6,44 FPS. La selección de ranura bajó a 3,38–5,54 FPS y la transición llegó a 6.145 ms sin imagen nueva. La mediana global de 12,25 ms y los 33,83 FPS globales están dominados por el logo. El percentil 95 fue 163,75 ms.

En f757021 la prueba independiente de WASAPI abrió AAudio a 48 kHz en estéreo. Hubo 39 callbacks, 7.840 cuadros enviados y cero pérdidas. Al suspender envíos intencionalmente durante 300 ms se perdieron 10.880 cuadros y el flujo se recuperó. Ambas pruebas completaron 32 eventos con resultado 0xaa000020. Las muestras eran silenciosas.

### Interfaz de Steam, audio del juego y certificados

Castlevania en f757021 conectó SteamNetworkingSockets012 y SteamNetworkingUtils004. La siguiente excepción de IL2CPP coincidió con la consulta SteamAPI_ISteamUser_GetVoiceOptimalSampleRate. El cuadro 16.384 seguía oscuro. En ce34ecd Hades II inicializó la salida AAudio de 48 kHz en estéreo. La última muestra del diagnóstico indicaba 520.192 cuadros de audio suministrados, 5.381 callbacks y 128 cuadros faltantes. La ejecución alcanzó 1.052 presentaciones antes de la conversión de conjunto de caracteres de scanf en un hilo de carga. La traza por sí sola no acredita sonido audible ni mezcla correcta.

El verificador de crypt32 comprueba el contenido encapsulado, los atributos firmados y la firma RSA del mensaje con SHA-256, SHA-384 o SHA-512. La prueba sintética rechaza mutaciones de contenido o firma. El certificado y su colección se conservan por separado. Validar la cadena de confianza y contrastar el hash PE con el contenido firmado son operaciones independientes que siguen pendientes.

### Perfil de Direct3D 12

Con `BLACK_LOAD_STATS=1`, las líneas `compat frame12` separan el tiempo de grabar comandos, ejecutar listas, publicar la imagen y traducir nuevos bloques. Incluyen totales de bloques, retornos al despachador y llamadas para la misma ventana. La CPU medida es la del hilo del traductor. Una ventana termina al acumular 120 presentaciones o transcurrir al menos dos segundos hasta la siguiente presentación.

Las muestras `compat pc12` cuentan qué bloques ejecuta cada hilo entre presentaciones. El intervalo varía entre 1 y 32.768 bloques para reducir coincidencias periódicas con el planificador. Las funciones se agrupan por la información de desenrollado del ejecutable cuando está disponible. El recuento indica frecuencia de ejecución. Para estimar el coste de un cambio hay que comparar las mismas escenas y volver a medir con el muestreo desactivado.

### Carga del SDK y proveedores de números aleatorios

Ghost en 6b0f6bb llegó a la verificación del mensaje del SDK con una longitud de 10.472 bytes, codificación 0x10001 y cabecera de parámetros de 32 bytes. El retorno 0x8009310b precedió al mensaje E-001. En la Mac, ambos módulos oficiales contienen un registro de 10.472 bytes con cabecera de ocho bytes. La prueba de regresión acepta el tamaño del registro cuando el puntero apunta al mensaje y la cabecera coincide. Rechaza cabeceras erróneas, contenido alterado y firmas modificadas.

Castlevania en d9faa90 conectó las interfaces de estadísticas, vídeo, juego remoto y cronología. La siguiente llamada sin traducir fue CryptAcquireContextW tras 11,12 s de ejecución y 12,76 s de lanzamiento. Su biblioteca solicita primero el proveedor Intel y luego el proveedor RSA predeterminado. Black admite contextos efímeros para generar bytes aleatorios del sistema. No abre contenedores de claves privadas.

Con la misma versión, Hades II alcanzó 5.925 presentaciones en la pantalla de carga con AAudio. Se detuvo en una lectura vectorial con máscara de FMOD. La prueba de cobertura en la Mac localizó cuatro instrucciones VMASKMOVPS pendientes en los cuatro rangos de la pila.

### Hades II con AAudio, firmas de Ghost y carga de Castlevania

En la Lenovo, Hades II con 743994f, 1920×1080 y MSAA desactivado superó la instrucción de FMOD, animó el menú y reconoció las tres pulsaciones mediante XInput. Se confirmó visualmente la selección de Jugar, una ranura vacía y la transición de carga. Hubo cortes de audio. En 5f7bbcb, con las mismas pulsaciones separadas por 15 y 12 segundos, la ejecución de la biblioteca de Microsoft alcanzó el recorrido de la pila de una función con rutina de terminación. Todavía se detuvo antes de la partida.

| Versión | Jugar seleccionado | Selección de partida | CPU de ejecución de listas por cuadro en la selección |
|---|---:|---:|---:|
| 743994f | 5,69 FPS | 4,93 FPS | 37,66 ms |
| 5f7bbcb | 5,55 FPS | 4,84 FPS | 37,60 ms |

Una pasada por versión no demuestra una mejora de rendimiento del menú. El muestreo identificó tres funciones de bink2w64.dll entre las de mayor actividad. `tools/frame-stats LOG [LOG...]` calcula los FPS usando la suma de cuadros y de tiempos entre pulsaciones. Omite las ventanas atravesadas por una pulsación y muestra las muestras descartadas. El tiempo de CPU de ejecución está incluido en el tiempo de CPU del cuadro.

Ghost en 1b699df verificó la firma principal de un archivo del SDK, obtuvo sus datos de proveedor y alcanzó SteamNetworkingSockets012, índice 24. Una consulta de firmante no devolvió datos y una solicitud de política adicional fue rechazada. No se confirmó que el SDK terminara de inicializar.

Castlevania en 1b699df completó 23.078 presentaciones en 150,11 s de ejecución, con otros 15,85 s del lanzador. El último cuadro muestreado seguía mostrando el indicador sobre negro. Tras avanzar la carga se recogieron dos programas DXBC y se detuvo la creación de un adjunto de profundidad con código Vulkan −2. Android denegó la lectura de estadísticas globales de CPU, pero continuaron las lecturas de recursos y las presentaciones.

La versión 1b699df aceleró el envío autenticado de datos gráficos. En la Lenovo, Hades II tardó 18,90 ms de CPU por cuadro en ejecutar listas durante la selección de Jugar y 21,64 ms en la selección de partida, frente a 33,37 y 37,60 ms en 5f7bbcb. Esta última pantalla pasó de 193,44 a 175,74 ms de CPU total por cuadro, con 4,84 y 5,29 FPS en ventanas de 41 y 66 cuadros. Las pulsaciones estuvieron más separadas en la segunda prueba. Falta repetir la comparación para aislar el efecto en los FPS. El muestreo atribuyó a tres funciones de la biblioteca de vídeo 7.822 de 16.844 muestras durante la selección de partida. La carga terminó en el mismo fallo de RtlUnwind.

### Ejecución de rutinas de terminación, DirectStorage y opciones de Unity

Con e5372ca la Legion superó 434 pruebas nativas y los programas x64 `longjump`, `bits` y `exception4`. En Hades II se seleccionaron Jugar y una ranura vacía con el mando en la pantalla de DroidDeck Black. Las ventanas completas registraron 5,91 FPS en Jugar y 5,39 FPS al seleccionar la ranura. Hubo cortes de audio. El runtime de Microsoft realizó dos recorridos de la pila con un manejador de terminación cada uno. La siguiente llamada pendiente durante la carga fue `_ecvt`. No se llegó a una escena controlable.

Ghost en la misma revisión superó la creación de un grupo de sondeo de Steam y se detuvo en `GetProcessWindowStation` desde dstoragecore.dll. El lanzador tardó 16,06 s y Black ejecutó 1,05 s. La consulta del SDK al proveedor de firma pedía la primera contrafirma. Aún no se había verificado ni devuelto su sello de tiempo. La solicitud independiente de una política adicional de firma se rechazó.

Con a12190e pasaron 438 pruebas nativas y los tres programas x64 anteriores. El mismo ejecutable de bits devolvió `0x9c9018ce` en 33.866 µs frente a 49.543 µs en e5372ca. Es una muestra por versión. Castlevania superó el error de memoria de Vulkan al preparar un adjunto de profundidad. El ensayo de diagnóstico por lotes completó 26.229 presentaciones fuera de pantalla en 204,64 s de ejecución, además de 19,39 s del lanzador. El cuadro 20.480 solo mostraba el indicador. En el 24.576 se distinguían un selector y varias opciones doradas con 8.725 píxeles no negros en la miniatura de 320×180. Se rechazaron ocho programas de vértices con una rama condicional. La ejecución terminó al llegar al límite de 10.500 millones de bloques. Faltan comprobaciones de legibilidad a resolución nativa y navegación con el mando.

Con la captura opcional habilitada se toman seis muestras adicionales entre los cuadros 20.480 y 65.536. `tools/frame-stats` admite también las ventanas de Direct3D 11. En ellas mide el tiempo de CPU dedicado a Present, que incluye el procesamiento de entrada al recibir la confirmación. Los marcadores de duración desde el arranque no se usan para calcular FPS.

### Inicio de partida y entregas de lectura

Con 2b1b6b1 pasaron 455 pruebas nativas de Android y los programas x64 `decimal`, `longjump`, `bits` y `exception4`. En Ghost se encontró el certificado de la contrafirma. La política adicional de firma siguió rechazándose. Tras 16,68 s de lanzador y 1,08 s de Black, la ejecución terminó en `GetLastActivePopup` desde dstoragecore.dll+0x268df. Los retornos de la pila concuerdan con una aserción al completar dos veces una lectura en DirectStorage 1.2.2. La reproducción aislada en la Mac obtuvo dos paquetes para una petición cuando se sumaba una notificación manual al retorno inmediato de ReadFile.

En Hades II, con MSAA desactivado para la prueba, el mando seleccionó Jugar y una ranura vacía. Las ventanas completas registraron 5,82 FPS en Jugar y 5,05 en la selección. Se observaron cortes de audio y una pausa de 5,84 s. Después de la animación de la ranura la pantalla quedó negra. El juego superó `_ecvt` y se detuvo en `strcoll` desde exe+0x3224f0. Se restauraron las opciones de lanzamiento y se confirmó IDLE.

En a6dc8ae pasaron 468 pruebas nativas en la Lenovo y los PE `collate`, `rmw-stack`, `rmw-sparse`, `bits` y `exception4`. Ghost superó la aserción de DirectStorage, leyó 110.963.536 bytes y alcanzó CreatePlacedResource en exe+0x41406c. La textura pedida era R16G16_UNORM de 32×32 con un nivel y alineación de 4096 bytes. El lanzador tardó 16,41 s y Black 1,14 s. Todavía no hubo presentación.

### Primer selector de Castlevania y carga de Hades II

Con a6dc8ae Castlevania presentó 18.525 cuadros a 1920×1080. Los intervalos en pantalla dieron p50 de 24,25 ms y p95 de 36,50 ms, con una pausa máxima de 17,42 s. El primer selector legible apareció unos 415 s después de la conexión. Abajo movió el foco del idioma del texto al de voz. Una pulsación larga de A permitió continuar con los valores iniciales. Se vio la elección del botón de confirmación. Al tocar A terminó el proceso. El registro se cortó en 262.144 bytes antes del motivo de salida, así que queda pendiente repetirlo con el informe completo.

Con 0fe7c91 pasaron 476 pruebas nativas y los PE `rg16_12`, `rg16_12-typed`, `bits`, `rmw-stack` y `collate`. Ghost superó la creación de la textura R16G16_UNORM. Tras siete órdenes de copia se detuvo al comprobar el estado de la textura en exe+0x5007fd, sin presentar imágenes. Se midieron 16,09 s de lanzador y 1,14 s de Black.

Hades II con 0fe7c91, MSAA desactivado y sin muestreo de CPU aceptó Abajo y A en el menú y A sobre una ranura vacía. El menú rondó los 6 FPS. Superó `strcoll`. Tras la animación de la ranura y una pantalla negra se vio la introducción animada con subtítulos y el título del juego. A continuación se detuvo en ExecuteCommandLists desde exe+0x2cbff por el límite de texturas de presentación. Hubo 7562 cuadros, una pausa de 5,93 s y cortes de audio. La velocidad al final fue de 4,31 a 5,25 FPS. Sin partida controlable. Se verificaron las opciones de lanzamiento restauradas y el estado IDLE.

### Copias de siete niveles en Ghost

En e4b410c se ejecutaron 480 pruebas nativas en la Lenovo y cuatro PE, entre ellos `rg16_mips12`. Ghost pasó la comprobación del estado de las copias. El siguiente fallo ocurrió al crear con CreatePlacedResource una textura R8_UNORM de 64×64×64 con un nivel desde exe+0x4c991e. Se leyeron 110.963.536 bytes. El lanzador tardó 16,98 s y Black 1,16 s. Se confirmó IDLE y la restauración de las opciones. Todavía sin imagen del juego.

Con e4b410c y `BLACK_LAB_BUFFERED11=1`, sin muestreo de CPU, el selector de Castlevania apareció en la captura de 203,92 s. En la prueba de a6dc8ae con muestreo la primera captura equivalente fue la de 414,75 s. Cambiaron varias condiciones a la vez. Con el selector visible se midieron 32–33 FPS estables. Una pulsación larga de A avanzó hasta la selección del botón de confirmación y una corta de A llevó a CreateVertexShader desde unityplayer.dll+0x90aaec. La firma conservaba una salida de usuario sin escrituras. El registro completo permitió recuperar el shader. Hubo 21.861 cuadros en pantalla y una pausa de 13,27 s durante la carga, sin faltantes de audio en la última ventana registrada. Opciones restauradas, IDLE confirmado.

### Primera escena de Hades II

El árbol de 2642317 pasó las 246 pruebas de ejecutables en la Mac. Se probó en la Lenovo antes de completar la traducción de un par nuevo de Ghost. En una comparación alternada contra e4b410c, con dos pares iniciales descartados y doce medidos por programa, la mediana del cambio por par fue de −10,75 % en `gpr-tables`, −12,08 % en `bits` y −4,94 % en `rmw-stack`. Se comprobó cada resultado.

Hades II con MSAA desactivado y muestreo de CPU registró 8,01 FPS en Jugar y 6,56 en el selector. Del cuadro 6386 al 6402 se seleccionaron y enviaron 390.130 bytes de geometría de 285.235.034 bytes de vistas combinadas. En el lote 7418 la caché tenía 61 entradas y aumentó su presupuesto a 512 MiB al necesitar 271.006.720 bytes. Tras la introducción se observó el primer escenario. Antes del cierre se midieron ventanas de 4 a 6 FPS y más de 850 dibujos por cuadro. Faltó verificar movimiento. La excepción de C++ en exe+0x2bfe3 vino después de rechazar un estado de triángulos con MultisampleEnable activo y una sola muestra. El informe de 302.179 bytes llegó completo.

En Ghost pasaron 484 pruebas nativas y los cinco PE, incluidos el volumen R8 y el muestreo 3D. Superó la textura de solo lectura y pidió una del mismo tamaño con ALLOW_UNORDERED_ACCESS en exe+0x413d15. Sin presentación. Se midieron 17,20 s del lanzador y 1,13 s de Black. En ambos juegos se restauraron las opciones de lanzamiento y se verificó IDLE.

### Validación de volúmenes y vistas

Con ff4a649 pasaron 493 pruebas nativas de la Lenovo y cinco PE. Se comprobaron las vistas UAV del volumen R8, la copia de los 262.144 valores, el muestreo en 3D y los dos dibujos con búferes RAW. Ghost superó la creación del volumen de escritura. El siguiente CreatePlacedResource en exe+0x413d15 pidió R11G11B10_FLOAT de 768×768 con permisos de renderizado y escritura. El lanzador tardó 16,68 s y Black 1,10 s. Se registraron 73 estados gráficos distintos, sin presentación. Opciones de lanzamiento restauradas e IDLE confirmado.

Con el mismo árbol y `/MSAA=false`, Hades II recibió Abajo y A para entrar en Jugar y A sobre una ranura vacía. Se midieron 7,79 FPS en el menú y 5,31 en las ranuras. La escena del bosque se vio 221 s después de la conexión. Las últimas tres ventanas de diez cuadros dieron 4,68, 4,91 y 4,62 FPS. Se alcanzaron 7830 cuadros con una pausa máxima de 5,81 s. Superó el estado de una muestra y después pidió un estado BGRA8 con profundidad D32 y cuatro muestras, que provocó una excepción de C++ en el mismo sitio. La aplicación cerró durante la prueba del stick, sin movimiento confirmado. Se restauraron las opciones y se verificó IDLE.

Con ff4a649 en Castlevania el mando confirmó el idioma y el botón A. Se superó el shader que impedía mostrar el brillo. La primera captura del idioma llegó a los 210 s y la de brillo a los 231 s. Se midieron 30–33 FPS en los dos primeros selectores, con una pausa anterior de 16,86 s. Tras aceptar el brillo predeterminado se cerró en CreateVertexShader desde unityplayer.dll+0x90aaec, con una entrada SV_VertexID en DXBC. Se presentaron 22.778 cuadros. Se verificaron las opciones de lanzamiento e IDLE.

En fbece0c pasaron 499 pruebas nativas de la Lenovo y cinco PE, incluidos `placed12`, `hdr12-packed`, `depth12-variant` y `mix-sse`. Ghost superó la superficie HDR anterior. La próxima petición de una textura R8_UNORM de 384×384, permisos de renderizado y escritura y heap de 196.608 bytes devolvió E_INVALIDARG. Luego el ejecutable leyó un puntero nulo en exe+0x414c9a. Sin imágenes. Se midieron 17,29 s de lanzador y 1,18 s de Black.

En Hades II con el mismo árbol se activaron BLACK_PROFILE y BLACK_LOAD_STATS con MSAA desactivado en el lanzamiento. El bosque apareció a los 244 s. Se aceptó la variante BGRA8 de cuatro muestras y se rechazó otra de RGBA16_FLOAT con cuatro muestras sin profundidad. Hubo 7657 cuadros, sin confirmar movimiento. De 437.491.893 retornos al anfitrión se registraron 353.170.107 por enlaces vacíos y 36.738.545 por conflictos. De las 3.514.964 invalidaciones por importaciones, 1.896.756 correspondieron a las doce ubicaciones de mayor frecuencia, con reservas y liberaciones alineadas y esperas de variables de condición. Los tiempos con este perfilador incluyen su sobrecoste. Se confirmó IDLE y la restauración de opciones en ambos juegos.

En la Lenovo, con doce pares medidos tras dos de calentamiento por ejecutable, de ff4a649 a fbece0c la mediana de `mix-sse` pasó de 12.553,5 a 7388,5 µs (−41,14 %). `lanes` varió −1,53 % y `bits` +0,18 %. Se comprobaron retornos, instrucciones e importaciones. Al pasar varios PE a `tools/compare-probes --serial`, las dos versiones de Black se transfieren una sola vez dentro de la misma reserva. Cada programa se transfiere por separado y mantiene su propia referencia.

### Comprobación de cuatro muestras y geometría

En la Lenovo con d77afee pasaron los seis PE de preparación, incluidos `vertexid11`, `depth12-msaa4` y `hdr12-msaa4`. Ghost superó la superficie R8 de 384×384 y se detuvo en la creación de un destino R16_FLOAT de 512×512. La pareja de shaders capturada necesitó una salida de un canal. No hubo presentación. El lanzamiento tomó 17,53 s y Black 1,15 s.

En Hades II con `/MSAA=false` el mando abrió Jugar y seleccionó una ranura vacía. El menú dio 8,41 FPS entre esas pulsaciones. El bosque apareció en la captura de los 193 s desde la conexión. Se superaron los estados de cuatro muestras y se registraron 7828 cuadros. La ejecución terminó al enviar un dibujo de 38.169 elementos al receptor de pantalla, que admitía 16.384. Las dos últimas ventanas completas dieron 5,91 y 5,05 FPS. Sigue pendiente confirmar movimiento. Al terminar ambos juegos se restauraron las opciones de inicio y se comprobó IDLE.

De fbece0c a d77afee, en doce pares tras dos de calentamiento, `import-aligned` pasó de 19.756 a 16.624 µs y de 307.506 a 110.021 retornos al anfitrión. Los tiempos de `gated-sse`, `mix-sse`, `bits` y `rmw-stack` variaron −9,64 %, −1,65 %, −0,69 % y −11,57 %. Son mediciones de cada ejecutable por separado.

En pruebas sin pantalla, `BLACK_TEST_SHADER_BATCH=1 tools/legion-cycle "$SERIAL" ghost` recoge hasta 16 combinaciones de etapa y máscara de capacidades DXIL rechazadas, con un límite total de 256 KiB. Las muestras se verifican por SHA-256 y quedan en `.local/diagnostics12`, fuera de las parejas de regresión.

### Prueba de dibujos grandes en la Lenovo

Con f0aa02e pasaron los seis PE de preparación, incluidos `textured12-large`, `hdr12-rgb10`, `hdr12-r16` e `import-ctype`. En doce pares frente a d77afee, la mediana de `import-ctype` pasó de 59.863,5 a 13.529,5 µs (−77,40 %). Se mantuvieron 525.322 salidas al anfitrión. Los controles `import-aligned`, `gated-sse` y `bits` variaron +1,30 %, −0,60 % y +0,16 %.

Ghost superó la superficie R16_FLOAT y rechazó una R8G8_UNORM de 2048×2048 con permiso de renderizado. El juego accedió después a una referencia nula. La captura diagnóstica reunió 15 combinaciones distintas de etapa y máscara DXIL en 95.972 bytes. La recuperación en la Mac falló con ValueError y no se añadió ningún shader al conjunto de regresión. Se comprobó la restauración de opciones y el estado IDLE.

### Primera partida con movimiento en Hades II

Con 4dea4be en la Lenovo, a 1920×1080 y `/MSAA=false`, el mando abrió Jugar y una ranura vacía. Tras el título de Érebo se observó al personaje en el círculo inicial. Se aplicó el eje X positivo durante 3,30 s y el negativo durante 3,15 s. El personaje se desplazó en ambas direcciones respecto al suelo y la cámara lo siguió. Se comprobaron la interfaz, los indicadores de salud y magia, la pausa y la vuelta al menú sin guardar. El recuadro de Steam siguió visible. Al elegir Salir en el menú principal, Black se detuvo en la importación CRT exit. Se recuperaron las opciones de lanzamiento y se verificó IDLE.

Las ventanas completas de los cuadros 7693–7893 dieron 201 cuadros en 37,64 s, equivalentes a 5,34 FPS. Cada cuadro consumió en promedio 176,96 ms de CPU del invitado, incluidos 7,08 ms al ejecutar listas de gráficos. El promedio fue de 762 dibujos y 189.870 retornos al anfitrión por cuadro. FMOD concentró las cuatro funciones con más muestras en ese intervalo. La sesión completa acumuló 13.805 faltas de datos de audio. Faltan fluidez, audio continuo y validación de juego sostenido.

Castlevania con f0aa02e aceptó idioma, confirmación y brillo predeterminados. Las dos últimas ventanas dieron 35,96 y 34,24 FPS. Tras superar la creación del shader de vértice sin atributos se detuvo en CreatePixelShader, en UnityPlayer+0x90ace3, al encontrar SV_Depth como única salida. Se restauraron las opciones y se verificó IDLE.

### Texturas de varias capas en Ghost y perfil de Érebo

Con 2b12b24 pasaron 516 pruebas en la Lenovo, con cuatro omitidas, y los siete PE de control, incluidas las dos pasadas de profundidad y los dos formatos de dos canales. Ghost superó el recurso RG8 anterior y pidió una textura RG8 de 2048 × 2048 en 12 capas con un nivel y permiso de renderizado. Se detuvo al crearla desde exe+0x413d15. Se recuperaron 15 muestras DXIL de SM 6.6, nueve de cómputo, cuatro de píxel y dos de vértice. Todas acceden al heap de recursos mediante índices dinámicos. Siete indexan también el de samplers. Estos accesos siguen pendientes.

En Érebo, entre los cuadros 7693 y 7893 de la sesión con 4dea4be, los hilos 15 y 14 sumaron el 70,98 % de 64.278 muestras de bloques sin descartes. La rutina de FMOD en +0x9e265 concentró 18.619. Los tiempos de los ejecutables SSE aislados variaron al cambiar el orden de las versiones f0aa02e y 4dea4be. En doce pares de `filter-sse` la mediana pasó de 20.017 a 16.343 µs. En la comparación inversa de 31 pares dio 18.633 y 17.197 µs respectivamente, ahora con 4dea4be primero. Falta medir el efecto sostenido durante una partida.

### Contadores de CPU y copia de texturas

En la Lenovo, de 2b12b24 a 060da62, 21 pares después de dos de calentamiento dieron −19,09 % en `filter-sse`, −16,37 % en `gated-sse`, −0,32 % en `mix-sse`, +0,08 % en `bits`, −7,97 % en `gpr-tables`, −1,18 % en `rmw-stack` y −1,53 % en `jitset`. Las medianas de retornos al anfitrión se mantuvieron en los siete casos.

Ghost con 060da62 superó la reserva de doce capas. La siguiente llamada desde exe+0x413d15 pidió R16_UNORM de 1024 × 1024 con permiso de escritura UAV. Sin presentación. Pasaron 521 pruebas nativas, con cuatro omitidas, y siete PE incluyendo `array12` y `crt-exit`.

Castlevania con 2b12b24 llegó al idioma a los 432,37 s desde el inicio de la conexión con la pantalla. La espera fue mayor que en la prueba anterior. Respuesta de mando confirmada en idioma, confirmación y brillo. Tras superar el shader de profundidad, el receptor se detuvo en una copia de textura con niveles sin inicializar. Unity detectó el cierre posterior del canal durante GetData. Se verificaron la restauración de las opciones y el estado IDLE.

### Mediciones en partida y selección de partida en 7dc3369

Con `/MSAA=false`, Hades II permitió mover al personaje a derecha e izquierda en Érebo. La cámara siguió al personaje. Se verificaron la pausa, la vuelta al menú principal y la salida normal. Entre los cuadros 7.724 y 7.936, `tools/frame-stats --frames 7724:7936 --threads` registró 213 cuadros a 5,34 FPS, con 176,67 ms de CPU por cuadro, de los cuales 7,43 ms correspondieron a la ejecución de comandos. La referencia anterior también dio 5,34 FPS. Los hilos 14 y 15 sumaron el 69,95 % de las 67.933 muestras de bloques. Esta fracción mide frecuencia de ejecución de bloques y no determina por sí sola el tiempo de CPU.

Castlevania superó la copia de texturas de la configuración inicial. El mando permitió aceptar el idioma, elegir el botón, aceptar el brillo, abrir el menú principal y seleccionar una partida nueva. Se registraron 13,38 FPS entre los cuadros 23.973 y 24.080 y 13,30 entre 24.094 y 24.201. Tras varios intervalos sin leer archivos, el intervalo terminado a los 553,83 s registró 1.015 lecturas por 76.272.874 bytes. El límite de 590 s terminó el ensayo en la pantalla de carga con salida 124. El receptor informó fin de canal. En ambos juegos se verificaron las opciones de Steam restauradas y el estado IDLE.

Ghost superó la creación de la superficie R16_UNORM. La siguiente solicitud sin soporte fue una textura 2D R8_UINT de 1920 × 1080, un nivel y permiso UAV.

### Descriptores de Ghost y tiempo de CPU por hilo

En ce71491, la Legion pasó 527 pruebas nativas con cuatro omitidas y los seis ejecutables `raw12-heap`, `raw12-root`, `placed12`, `array12`, `blankmips11` y `blankmips11-bc1`. Ghost superó la creación de R8_UINT. La siguiente solicitud desde exe+0x41406c fue una textura BC6H_UF16 de 256 × 256 con 102 capas, seis niveles y alineación de 4 KiB. La ejecución de diagnóstico de shaders se detuvo antes del primer cuadro. En la reproducción de los estados rechazados se registraron 99 apariciones de 44 combinaciones distintas. Entre los casos pendientes están varios destinos de color simultáneos, pases de profundidad y teselación.

Con `BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1`, el traductor toma el reloj de CPU del hilo anfitrión al cambiar de hilo invitado. Se atribuye cada intervalo al hilo saliente, incluyendo el trabajo del planificador. El total se corta en el mismo instante que la ventana de cuadros. Las esperas sin ejecutar quedan fuera del tiempo de CPU. Esta medición es opcional porque añade una consulta al reloj en cada cambio. `tools/frame-stats --threads` informa `cpu_share` para ventanas completas y lo distingue del porcentaje de muestras de bloques. Cada ventana informa los ocho mayores consumos entre los primeros 64 hilos. El resto se acumula en `other`.

Castlevania con ce71491 y un límite de 1100 s avanzó desde la selección de idioma hasta Nueva partida. Se registraron 35.036 presentaciones en la pantalla y siete intervalos superiores a 1024 ms. Durante la carga Unity solicitó un shader con `resinfo_uint` de Texture2D. El traductor se detuvo en esa instrucción. Se conservó una copia local para verificar la traducción sin volver a cargar el juego. Todavía falta comprobar el resultado en la escena.

En edac259 se completaron 536 pruebas en la Legion con cuatro omitidas y ocho PE. Se verificaron los resultados de `miparray12`, `resinfo11` y `linelist12`. Ghost superó la textura BC6H_UF16 de 102 capas. La siguiente solicitud sin soporte en CreatePlacedResource fue una superficie RGBA16_FLOAT de 256 × 256 con seis capas, ocho niveles y permiso UAV. El registro ampliado separó 73 estados rechazados distintos en 97 solicitudes. Las salidas adicionales ahora distinguen estados antes agrupados, por lo que el número de estados distintos no es comparable con el anterior. Se restauraron las opciones de lanzamiento y se confirmó IDLE.

Se compararon los CLI de 02a5306 y edac259 en la Legion alternando el orden, con dos rondas de calentamiento. En 17 pares bajaron los tiempos medianos de `cmp-bytes-sparse` de 5528 a 4207 µs y de `decode-bytes-sparse` de 6636 a 5675 µs. En sentido inverso con 23 pares, la referencia dio 5465 y 6665 µs frente a 4189 y 5717 µs del candidato. `walk-bytes` empeoró de 6451 a 6838 µs y de 6484 a 6831 µs. `gated-sse` empeoró de 5589 a 5896 µs y de 5605 a 5757 µs. Los despachos y resultados coincidieron. Las medianas corresponden a cargas sintéticas.

### Érebo con 50e16bc y superficies de Ghost con 0993278

En 50e16bc se verificaron el inicio desde una ranura vacía, movimiento a derecha e izquierda con desplazamiento de cámara, pausa y salida al menú sin guardar. Sigue presente la ventana flotante de Steam sobre parte de la escena. Se confirmó la restauración de opciones y el estado IDLE. En los cuadros 7759 a 7989, con MSAA desactivado y medición por hilo, hubo 231 cuadros a 5,24 FPS. Los intervalos p50, p95 y p99 fueron 189,09, 240,89 y 270,55 ms. El mayor fue 294,74 ms. Cada cuadro consumió 179,86 ms de CPU, de los cuales 6,72 ms fueron de ejecución de comandos. Los hilos 15 y 14 asociados a FMOD recibieron el 48,81 % y el 15,79 % de la CPU. Hubo 193.096 despachos al anfitrión por cuadro. De los 44.990 borrados completos de enlaces, al menos 39.013 se atribuyeron a dos sitios de CopyDescriptorsSimple.

Ghost con 0993278 superó RGBA16_FLOAT de seis capas. La siguiente solicitud fue RGBA32_UINT de 64 × 64 con 102 capas, seis niveles y permiso UAV. Se verificaron 540 pruebas nativas con cuatro omitidas y siete PE, incluido `miparray12-rgba16`. Sin presentación, con opciones de Steam restauradas y vuelta a IDLE.

La comparación de `descriptor-copy12` entre 0993278 y 0936d47 con 13 pares y dos de calentamiento conservó el resultado, las instrucciones y el número de importaciones. Los despachos al anfitrión bajaron de 150.058 a 100.060 y la mediana pasó de 20.566 a 19.601 µs. Es una prueba aislada con 50.000 copias adicionales.

### Coste del traductor en Érebo

`tools/frame-stats --threads --pacing --jit --frames 8373:8612 LOG` muestra los despachos al anfitrión, llamadas importadas, bloques compilados y tiempo de compilación por cuadro en ventanas completas. La selección exige los cuatro contadores en cada ventana. Se puede usar con D3D11 y D3D12.

Con 0936d47 se repitieron la selección de ranura vacía, el movimiento a derecha e izquierda, la pausa y la salida sin guardar. Las dos mediciones duraron unos 44 segundos, con MSAA desactivado y medición por hilo. Las pulsaciones y la temperatura pueden variar entre partidas.

| Medida en Érebo | 50e16bc | 0936d47 |
| --- | ---: | ---: |
| Cuadros | 231 | 240 |
| FPS | 5,24 | 5,45 |
| Intervalo p50 en ms | 189,09 | 181,94 |
| Intervalo p95 en ms | 240,89 | 223,94 |
| Intervalo p99 en ms | 270,55 | 265,27 |
| CPU por cuadro en ms | 179,86 | 173,05 |
| Compilación por cuadro en ms | 0,044 | 0,037 |
| Despachos al anfitrión por cuadro | 193.096 | 141.120 |
| Borrados completos de enlaces por cuadro | 194,76 | 11,02 |
| Porcentaje de CPU de los hilos 14 y 15 | 64,60 | 64,51 |

En ambas ventanas todos los cuadros superaron 100 ms. Con 0936d47 persistieron los cortes de audio y la ventana flotante de Steam. Se verificaron las opciones restauradas y el estado IDLE.

Al abrir Black con `FLAG_ACTIVITY_NO_USER_ACTION`, la Legion ocultó la ventana flotante pero suspendió la sesión de DroidDeck. Al reanudar, el primer envío de vídeo dio `Broken pipe`. Se retiró la opción experimental. El inicio habitual mantuvo la sesión en READY con la ventana flotante activa.

En 113fdfa la Legion verificó 542 pruebas nativas con cuatro omitidas y ocho ejecutables x64. Ghost superó la textura de 102 capas RGBA32_UINT. La siguiente solicitud de CreatePlacedResource desde exe+0x413d15 fue una textura RGBA16_FLOAT de 512 × 512, una capa, cinco niveles y permiso UAV. El diagnóstico también registró un shader de cómputo con el bit de funciones DXIL 0x02000000 pendiente. No hubo presentación. Se verificaron las opciones restauradas y el estado IDLE.

En 77976c9, sin la opción experimental de primer plano, Castlevania superó la instrucción de consulta de textura al cargar Nueva partida. Tras 35.098 presentaciones, el siguiente rechazo fue CreatePixelShader con la instrucción DXBC 11. Se capturó el shader para la prueba en la Mac. Hubo seis intervalos superiores a 1.024 ms, con un máximo de 12,82 s. No se alcanzó una escena controlable. Se verificaron la restauración de las opciones de Steam y la vuelta a IDLE.

### Medición de Érebo con 4f95405

Medimos las ventanas completas de los cuadros 7616 a 7900 con MSAA desactivado, audio a 48 kHz y captura de tiempos por hilo. La salida de DXGI fue 1920 × 1080, la pantalla de Android 3040 × 1904. Se verificaron el desplazamiento en ambos sentidos, el movimiento de cámara, la pausa, la vuelta al menú sin guardar y la salida normal. Steam quedó inactivo y sus opciones de lanzamiento se restauraron. La ventana flotante de Steam sigue ocultando parte del lado derecho.

| Medida en partida | 0936d47 | 4f95405 |
| --- | ---: | ---: |
| Cuadros | 240 | 285 |
| FPS | 5,45 | 6,87 |
| Intervalo p50 en ms | 181,94 | 145,16 |
| Intervalo p95 en ms | 223,94 | 199,77 |
| Intervalo p99 en ms | 265,27 | 234,46 |
| CPU por cuadro en ms | 173,05 | 134,23 |
| CPU al ejecutar listas en ms | 7,19 | 7,06 |
| Porcentaje de CPU de los hilos 14 y 15 | 64,51 | 53,77 |

La carga y la cinematográfica se excluyen de los intervalos. Los 7,06 ms son CPU del envío de listas. No se midió por separado el tiempo de GPU. En la sesión completa se observaron cortes de audio. Dos recorridos de juego independientes no aíslan la contribución de cada cambio.

En 17 pares entre 77976c9 y e34eb6d, los tiempos medianos de `pcm-filter`, `pcm-filter-sparse` y `pcm-filter-split` variaron −4,79 %, −37,08 % y −25,93 %. Se observaron +2,69 % en `gated-sse`, −0,38 % en `cmp-bytes-sparse` y +3,65 % en `walk-bytes`. En 19 pares entre e6cfaad y c7cae3f, `semaphores` pasó de 13.449 a 10.608 µs y la variante con 256 regiones de 24.358 a 21.608 µs. En otros 21 pares de c7cae3f a 4f95405, la variante con regiones pasó de 21.471 a 10.937 µs y la básica de 10.565 a 10.605 µs.

Con 4f95405, Ghost superó la reserva RGBA16_FLOAT de cinco niveles. Se verificaron 551 pruebas Rust con cuatro omitidas y nueve ejecutables de control en la Legion. La creación de estados de profundidad sin salidas de color incluye una etapa de píxel de 1124 bytes. El juego se detuvo en CopyTextureRegion antes de la primera presentación.

La captura adicional 86780d6b de Ghost sigue pendiente. Tanto 4f95405 como la variante con el modo de pantalla rechazaron la firma de entrada de vértices y el valor de sistema de píxel. Se conserva el par en el directorio local de diagnósticos D3D12 para su implementación y se mantienen los 43 pares anteriores como regresiones.

En la Legion, 21 pares entre 4f95405 y d5fd44b, tras dos rondas de calentamiento, pasaron de 10.661 a 9.117 µs en `semaphores` y de 10.950 a 9.444 µs en `semaphores-sparse`. Las dos comparaciones conservaron el resultado y el número de despachos.

Hades II con d5fd44b, MSAA desactivado y DXGI a 3040 × 1904 con tres búferes. En Érebo respondieron los dos sentidos del mando y la pausa. Entre los cuadros 8272 y 8538 se registraron 267 cuadros a 6,08 FPS. La mediana fue de 157,60 ms, p95 de 230,16 ms y p99 de 279,44 ms. La CPU de la máquina virtual usó 150,37 ms por cuadro. T15 y T14 sumaron 59,75 % de ese tiempo. El contador de muestras ausentes se mantuvo en 245.824 durante el segmento y terminó en 733.728 en la sesión completa. La ventana flotante de Steam cubrió parte del lado derecho. Se salió sin guardar desde una ranura vacía, se obtuvo exit=0 y se verificaron la restauración de opciones de Steam y el estado IDLE.

Con 5784137 en la Legion pasaron 580 pruebas del núcleo (cuatro omitidas) y 16 ejecutables x64 de control, incluidas copias de subrecursos, lecturas de búfer estructurado, píxel sin salidas, índices circulares y bloqueos en memoria dispersa. El primer intento de inicio encontró metadatos de Steam incompletos antes de cambiar opciones o arrancar el juego. Tras confirmar en la misma sesión propiedad, instalación y suscripción, carpeta de instalación, opciones vacías y juego detenido, se lanzó Ghost. El juego superó la copia de textura y se detuvo al crear una superficie de color de 1920 × 1080 en formato 11 con indicadores 5. Steam restauró las opciones y volvió a IDLE. El par 86780d6b pasó al conjunto de 44 regresiones. El nuevo par eb031c7a sigue pendiente de traducción de ambas firmas DXIL.

Para comparar intervalos D3D12 de dos sesiones bajo el mismo modo, usar `tools/compare-frames --baseline LOG1 INICIO:FIN --candidate LOG2 INICIO:FIN --hz 120`. Elegir el mismo recorrido y los mismos ajustes y utilizar únicamente ventanas completas de Present. Se comprueban el identificador de Steam, el modo, los búferes, la resolución y la continuidad de las ventanas. El audio corresponde a los últimos contadores acumulados observados antes de los dos límites. Se omite si faltan muestras de referencia. Los tiempos de CPU corresponden al hilo de la máquina virtual.

Con 5784137, Hades II llegó al menú nativo y recibió tres entradas en el receptor sin que SDL leyera XInput. La conexión cambió de activa a inactiva y volvió a activa al comenzar la presentación con tres búferes. Se cerró la pantalla desde Inicio, sin elegir partida. Steam recuperó sus opciones y quedó en IDLE. En la Mac, intercalar esa desconexión durante el primer escaneo y reconectar antes del registro de notificaciones reprodujo el fallo en tres de tres pruebas con la DLL local. Tomar el estado actual al responder a cada presentación mantuvo el mando en tres de tres. Falta comprobar esa corrección en Android.

## Hades II en Érebo a resolución nativa

En e9ef3d0 se detectó el mando en el primer paquete sin la baja temporal. Se verificaron en pantalla la elección de una ranura vacía temporal, el desplazamiento en ambos sentidos con movimiento de cámara, la pausa y la salida sin guardar. El juego y el receptor devolvieron 0. Se comprobaron IDLE y restauración de las opciones de lanzamiento. La ventana flotante de Steam todavía cubre parte de la derecha.

Ambas pruebas se hicieron en la Legion a 3040 × 1904, tres búferes y MSAA desactivado. Son recorridos de duración similar con mandos, sin pantalla de carga, cinemática ni pausa. No aíslan el efecto de cada cambio y la simulación recorrió distintas distancias.

| Medición | d5fd44b | e9ef3d0 |
| --- | ---: | ---: |
| Intervalo de cuadros | 8272–8538 | 11540–12022 |
| Cuadros | 267 | 483 |
| Segundos | 43,904 | 43,169 |
| FPS | 6,081 | 11,189 |
| Intervalo p50 en ms | 157,597 | 84,666 |
| Intervalo p95 en ms | 230,165 | 130,401 |
| Intervalo p99 en ms | 279,440 | 145,679 |
| CPU de la VM por cuadro en ms | 150,373 | 75,652 |
| Retornos al anfitrión por cuadro | 148.001 | 118.790 |
| Borrados completos de enlaces por cuadro | 10,022 | 3,215 |

En e9ef3d0 ninguno de los 483 cuadros entró en los 8,33 ms necesarios para 120 FPS. El contador de audio no sumó pérdidas en ese intervalo, pero llegó a 75.456 cuadros ausentes en la sesión completa. Los hilos 14 y 15 consumieron el 39,58 % del tiempo de CPU de la VM. De las 48.266 muestras de salidas nativas, el 75,71 % correspondió a colisiones de enlaces y el 7,24 % a entradas vacías. Las proporciones describen frecuencias de eventos y no tiempo de CPU.

### Hades II en Érebo con e94dbd5

Con el mismo modo de 3040×1904 a 165 Hz, tres buffers y MSAA desactivado, la primera respuesta de XInput llevaba el paquete 1. Se inició la partida en una ranura temporal vacía, se comprobaron ambos sentidos del eje horizontal, el movimiento de la cámara y la pausa. Se volvió al menú sin guardar y se salió con código 0. La ventana flotante de Steam aún cubría parte del lado derecho. Se verificaron opciones de lanzamiento restauradas e IDLE.

| Medida | e9ef3d0 | e94dbd5 |
| --- | ---: | ---: |
| Intervalo de cuadros | 11540–12022 | 11546–12063 |
| Cuadros | 483 | 518 |
| Segundos | 43,169 | 42,888 |
| FPS | 11,189 | 12,078 |
| Intervalo p50 en ms | 84,666 | 79,115 |
| Intervalo p95 en ms | 130,401 | 128,892 |
| Intervalo p99 en ms | 145,679 | 141,417 |
| CPU de la VM por cuadro en ms | 75,652 | 68,892 |
| Retornos al anfitrión por cuadro | 118.790 | 68.559 |
| Borrados completos de enlaces por cuadro | 3,215 | 2,075 |

Cada columna corresponde a un recorrido. En el nuevo intervalo hubo 68 cuadros de más de 100 ms y ninguno dentro del presupuesto de 8,33 ms. No hubo pérdidas de audio durante el intervalo. El contador acumuló 54.464 muestras ausentes en la sesión. De las 26.753 salidas muestreadas, el 56,92 % correspondió a colisiones. De los borrados completos, 518 salieron de la presentación de cuadros y 335 de la restauración del contexto de salto.

### Ghost en e94dbd5

La Legion pasó las 26 sondas previas. Tras la inicialización de Steam se registraron cinco estados fijos rechazados. Se superó la creación de RGBA16_UNORM y se rechazó una textura RGBA16_FLOAT de 1920×1080 con destino de render y acceso desordenado. La llamada devolvió 0x80070057 y el juego se detuvo al leer una dirección nula. El registro confirma la restauración de las opciones y el retorno a IDLE.

### Castlevania en a7fb27f y Ghost en 0fb43ce

En la Legion, Castlevania respondió a cinco pulsaciones de confirmación durante el arranque, idioma e inicio con perfil temporal. Superó la interrupción anterior por el opcode DXBC 11. Se registraron 35.724 presentaciones antes del límite de identificadores de geometría de pantalla en CreateBuffer, todavía en la carga. Queda por comprobar el movimiento en partida.

Antes de Ghost pasaron las 42 sondas de Android. Se superó la creación de la textura RGBA16_FLOAT de 1920×1080. Ghost mostró el aviso de memoria de vídeo y se interrumpió en MessageBoxW. Ese aviso por sí solo no identifica qué reserva falló. Se comprobó la vuelta a IDLE y la restitución de opciones de inicio en ambas sesiones.

### Hades II en Érebo con 6cf6523

La Legion mantuvo el modo de 3040×1904 a 165 Hz con tres buffers, MSAA desactivado y la ventana flotante de Steam sobre la esquina inferior derecha. La entrada de XInput devolvió el paquete 1. Se comprobó el movimiento horizontal en ambos sentidos con seguimiento de cámara desde una ranura temporal vacía. La pausa y la salida sin guardar devolvieron el juego al menú, desde donde se cerró normalmente. Steam recuperó sus opciones e IDLE.

| Medida | e94dbd5 | 6cf6523 |
| --- | ---: | ---: |
| Cuadros | 11546–12063 | 11635–12193 |
| Duración en s | 42,888 | 42,684 |
| FPS | 12,078 | 13,096 |
| p50 en ms | 79,115 | 71,610 |
| p95 en ms | 128,892 | 117,589 |
| p99 en ms | 141,417 | 131,316 |
| CPU de la VM en ms por cuadro | 68,892 | 62,649 |
| Borrados completos de enlaces por cuadro | 2,075 | 0,453 |
| Cuadros de más de 100 ms | 68 de 518 | 48 de 559 |

Una pasada por versión. Ningún cuadro del intervalo cumplió 8,33 ms. En ambas ventanas hubo cero pérdidas de audio. En la sesión completa de 6cf6523 se registraron 65.568 cuadros de audio ausentes. Desaparecieron los borrados completos por Present. De los 253 borrados completos restantes, 86 coincidieron con la solicitud de listas de dispositivos desde el juego. El siguiente ensayo cubre la lista, su consulta y su destrucción sin reutilizar enlaces si el último error o la estructura de salida pueden pisar código.

### Ghost en 9c9c049

Pasaron 47 sondas Android y 613 pruebas Rust con 4 omitidas. No reapareció el aviso de memoria de vídeo. Tras el rechazo 0x887a0004 de una textura colocada R32_FLOAT de 960×540 con ALLOW_RENDER_TARGET y ALLOW_UNORDERED_ACCESS se produjo un acceso nulo. El registro conservó también rechazos de shaders DXIL. Se comprobó la restitución de las opciones de Steam y la vuelta a IDLE.

### Mediciones en 790ea93, 55c686f y 98bc81f

Castlevania en 790ea93 superó la detención de geometría de la ronda anterior. El receptor terminó tras 31.014 presentaciones con error Vulkan −2 al crear un recurso D3D11. El envío falló después del cierre del receptor. No llegó a una partida controlable. Durante la carga, la selección automática de CPU produjo intervalos de 18 a 20 presentaciones por segundo. Restringir el hilo principal de Black al núcleo 7 produjo intervalos cercanos a 30. La carga cambió de fase y no se debe extrapolar ese valor al juego.

En Hades II se compararon partidas nuevas en Érebo a 3.040 × 1.904, 165 Hz, sin MSAA, con el panel de Steam cubriendo parte del cuadrante inferior derecho. El mando movió al personaje y la cámara en ambos sentidos, abrió la pausa y permitió salir sin guardar. La selección automática de CPU se mantuvo durante los dos recorridos.

| Ventana | 6cf6523 | 55c686f |
|---|---:|---:|
| Cuadros | 11635–12193 | 12182–12677 |
| Duración en segundos | 42,684 | 42,923 |
| FPS | 13,096 | 11,555 |
| Mediana en ms | 71,61 | 79,25 |
| Percentil 95 en ms | 117,59 | 140,39 |
| CPU en ms por cuadro | 62,65 | 72,51 |
| Retornos a la VM por cuadro | 60.707 | 34.636 |
| Cuadros por debajo de 8,33 ms | 0 | 0 |

La segunda pasada fue un 11,8 % más lenta y tuvo más llamadas por cuadro. Una sola pasada por versión no permite atribuir la causa. La nueva reserva resuelve parte de las salidas sin volver a la VM. El umbral de vaciado también cambió. Ambas ventanas registraron cero muestras de audio perdidas. La sesión completa de 55c686f perdió 58.240. Después del movimiento se alternaron cuatro ventanas sin desplazar al personaje. Con selección automática se obtuvieron 14,53 y 14,02 FPS. Con el hilo principal fijado al núcleo 7 se obtuvieron 12,82 y 14,10. Se restauró la afinidad original y se conservó la selección automática.

Ghost en 98bc81f pasó 58 sondas de Android y 624 pruebas Rust con 4 omitidas. El juego avanzó más allá del rechazo de R32_FLOAT de 960 × 540. El siguiente fallo fue RG32_FLOAT (DXGI 16) de 240 × 135, con usos RTV y UAV. La nueva captura de píxel también contiene la operación DXIL 83 aún rechazada. Se cerraron las sesiones con opciones de Steam restauradas y DroidDeck en IDLE.

### Compilación DXIL en la Adreno 840

La prueba independiente usa la revisión de dxil-spirv de [la comparación de Mac](mac.md#comparación-del-compilador-de-proton). Definir `src` con la ruta absoluta de esa copia de confianza y `DXC` con el compilador de HLSL. Requiere CMake, Ninja y el NDK.

```sh
build="$PWD/.local/dxil-reference-android"
ndk=${ANDROID_NDK_HOME:-"$ANDROID_HOME/ndk/27.3.13750724"}
cmake -S "$src" -B "$build" -G Ninja -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
  -DCMAKE_TOOLCHAIN_FILE="$ndk/build/cmake/android.toolchain.cmake" \
  -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-31 -DANDROID_STL=c++_static \
  -DCMAKE_SHARED_LINKER_FLAGS=-llog -DCMAKE_BUILD_TYPE=Release -DDXIL_SPIRV_CLI=OFF
cmake --build "$build" --target dxil-spirv-c-shared -j4
DXC="$DXC" tools/build-reference-compute "$src" "$build" .local/reference-device
```

Se ejecutó `black-reference-compute` junto a `libdxil-spirv-c-shared.so` en un directorio de ensayo privado de la Lenovo. La biblioteca ARM64 tradujo el DXIL de `probes/dxil/reference.hlsl` a 1.016 bytes de SPIR-V. Ocho por ocho grupos de ocho por ocho hilos escribieron en un búfer de almacenamiento. Las cuatro componentes de los 4.096 píxeles coincidieron con el cálculo en CPU. Se verificó IDLE antes y después de la ejecución y se retiraron los dos binarios. La sonda no inicia Steam ni interpreta shaders capturados de terceros en la GPU. La biblioteca sigue fuera de la APK y del camino de ejecución de los juegos. Queda por implementar el enlace de recursos y validar los resultados de cada etapa real.

### Pruebas de 4350a00 en la Legion

La sonda de cómputo independiente dio 4.096 píxeles correctos. La Adreno 840 expuso índices no uniformes de imágenes de lectura y de almacenamiento, arrays de descriptores en ejecución, enlace parcial, imágenes de almacenamiento sin formato para lectura y escritura y hasta siete conjuntos. El controlador enumeró tres heaps y no anunció VK_EXT_memory_budget. En ausencia de la extensión no se interpretan los ceros de uso y presupuesto como memoria disponible.

En 21 pares por prueba frente a 0b29aec, la mediana de tiempo de CPU en `scalar-chain-staggered` cambió −0,24 % en Android. El rango de las seis pruebas fue de −0,63 % a +0,39 %. El beneficio medido en la Mac no se repitió en la Legion.

Pasaron las 649 pruebas Android activas, con cuatro omitidas, y los 70 ejecutables de control. En el arranque de diagnóstico de Ghost se validó la sesión de Steam y se superó el bloqueo de RG32_FLOAT. La siguiente detención en CreatePlacedResource fue una textura D32_FLOAT de 2.048 × 2.048 con ocho capas de profundidad. Quedan rechazos de shaders de cómputo y píxel. La captura de diagnóstico subió de 29 a 31 shaders individuales. Steam recuperó las opciones anteriores y DroidDeck volvió a IDLE.

### Compatibilidad de CPU y tiempo de las pruebas de audio

`tools/check-android-lanes --serial SERIAL --fex RUTA_FEX --black BINARIO_ARM64` genera los PE en la Mac, requiere DroidDeck en IDLE, adquiere el bloqueo de la tablet y comprueba cada resultado con el mismo lector que en Mac. La prueba falla si falta una respuesta, si cambia el orden de los casos o si una sola salida difiere. Se ejecuta sin iniciar Steam.

En la Legion, 4350a00 pasó 219 de 231 casos de SSELanePreservation y rechazó los 12 de AES, SHA y PCLMUL. En 1aff806 pasaron los 231, con 3.396 palabras de 64 bits verificadas. La misma versión pasó los 231 en la M3 Pro. Esta cifra corresponde a la conservación de registros de esa familia, no a la cobertura total del traductor x86.

En 23 pares alternados por variante, la mediana de `scalar-feedback` pasó de 9.548 a 7.519 µs y la de `scalar-feedback-indexed` de 9.549 a 7.509 µs. Ambas sondas usan 1,1 millones de vueltas y alternan operaciones escalares con copias de registro completo. Los tres controles quedaron entre −0,58 % y +0,19 %. Se midieron los tiempos de los ejecutables, sin convertirlos en estimaciones de FPS.

### Érebo en 1aff806

Mismo modo de 3.040 × 1.904 a 165 Hz con tres búferes y MSAA desactivado, menú, ranura vacía en memoria y partida nueva. Se verificaron desplazamiento y cámara con el stick en ambos sentidos, pausa, vuelta al título sin guardar y salida normal con código 0. La ventana flotante de Steam siguió cubriendo parte de la derecha. Las opciones se restauraron y se confirmó IDLE.

| Medida | 55c686f | 1aff806 |
| --- | ---: | ---: |
| Intervalo de cuadros | 12182–12677 | 11497–12054 |
| Segundos | 42,923 | 42,968 |
| FPS | 11,555 | 12,987 |
| Mediana en ms | 79,251 | 60,911 |
| p95 en ms | 140,393 | 162,099 |
| p99 en ms | 181,114 | 192,311 |
| CPU en ms por cuadro | 72,511 | 58,673 |
| Cuadros en 8,33 ms o menos | 0 | 0 |
| Muestras de audio ausentes | 0 | 8.160 de 2.067.840 |

Una sola comparación por versión no permite atribuir la variación al cambio de SIMD. En el registro completo de 1aff806 faltaron 428.416 cuadros de audio, incluidos los períodos de carga. El promedio de juego sigue cerca de los 13,096 FPS de la versión anterior a 55c686f.

### Cómputo con enlaces fijos en la Adreno

El ejecutable de prueba ARM64 comparó la ruta de Black y la ruta especializada de dxil-spirv, manteniendo el mismo resolvedor de índices y el mismo backend de Vulkan. Se comprobaron los 71.680 píxeles de siete programas sintéticos por ruta y coincidieron los cinco rechazos. La compilación de prueba no se utilizó en ninguna partida. En la Mac se validaron los 31 shaders individuales de diagnóstico de Ghost con la biblioteca y cinco con Black. El prototipo de enlaces fijos admitió cuatro de los 19 de cómputo. No se enviaron esos shaders del juego al dispositivo en esta prueba.

### Control de recursos y arranque con 90d18df

En la Adreno 840, las 25 comprobaciones del binario de pruebas de enlaces fijos pasaron. La adicional ejecutó 10.240 comprobaciones de píxel con cargas RAW parciales, coordenadas fuera de la imagen y grupos de cómputo más allá del destino. El perfil protegido admite tres de las diecinueve capturas de cómputo en análisis estático. La captura con bucles dependientes de datos se excluyó del ensayo físico.

Pasaron 658 pruebas de unidad Android, con cuatro omitidas, y 81 sondas PE. Ghost, en modo de diagnóstico de shaders, superó el arreglo de profundidad D32 de 128 MiB. Se detuvo al solicitar un arreglo RGBA32_FLOAT de 256 × 256 con 13 capas, una muestra y los indicadores de render target y UAV. El lanzador tardó 32,58 s y Black ejecutó 329.115.714 instrucciones en 2,04 s. Quedaron además rechazos de cómputo y de estados gráficos con teselación. Se verificaron la restauración de las opciones de Steam y la vuelta a IDLE.

### Carga de la cámara en Érebo, a37cca8

Se ejecutó Hades II a 3040 × 1904, 165 Hz, sin MSAA y con espera cooperativa. Se inició desde una ranura vacía en memoria. Se verificaron movimiento a derecha e izquierda con el stick, cámara, pausa, salida sin guardar, vuelta al menú y cierre normal. La superposición de Steam sigue tapando la esquina inferior derecha. La sesión dejó las opciones anteriores y terminó en IDLE.

| Indicador | 1aff806, cuadros 11497–12054 | a37cca8, cuadros 5558–6070 |
| --- | ---: | ---: |
| Tiempo de pared en s | 42,968 | 42,955 |
| FPS | 12,987 | 11,943 |
| Mediana en ms | 60,911 | 75,162 |
| p95 / p99 en ms | 162,099 / 192,311 | 143,035 / 201,577 |
| MiB de textura repetida por cuadro | 0,368 | 10,737 |
| CPU de texturas en ms por cuadro | 0,392 | 10,448 |
| Muestras de audio perdidas | 8160 | 480 |

En ambas ejecuciones, cero cuadros cumplieron 8,33 ms. Se modificaron varias rutas y varió el recorrido. La combinación empeoró los FPS y redujo los cortes de audio observados. La ampliación al tamaño justo de una textura volvió a expulsar otras imágenes que hacían falta en el lote siguiente. Se ensaya el mismo crecimiento geométrico de las reservas simultáneas, con el tope anterior de 768 MiB. La métrica de presentación diferida mide el envío. El tiempo de respuesta de la GPU se superpone al trabajo de otros hilos.

### Comparaciones de punto flotante, 11cc621

En la Legion se alternaron 23 pares por sonda tras cuatro de calentamiento frente a a37cca8. Las medianas de tiempo de ejecución bajaron 23,85 % en COMISS, 10,11 % en doble precisión, 26,88 % con operando en memoria y 20,65 % en VEX. Los dos controles de realimentación cambiaron +0,05 % y +0,22 %. Se comprobaron el retorno, las instrucciones traducidas y las llamadas importadas en cada pasada.

La variante de laboratorio con traducción nativa protegida de DXIL superó 34 casos sintéticos en la Adreno, nueve positivos y ocho rechazos por ruta. Se mantiene opcional hasta validar firmas, formatos y recursos de los despachos reales.

### Texturas de Érebo y volúmenes de Ghost, e4a612d

Hades II volvió a entrar en Érebo desde una ranura vacía en memoria, a 3040 × 1904, 165 Hz, sin MSAA y con espera cooperativa. Se verificaron los dos sentidos del stick, el desplazamiento de la cámara, la pausa, la salida sin guardar y el cierre desde el menú. La ventana flotante de Steam sigue visible. La caché creció a 512 MiB en el lote 4298 y a 768 MiB en el 4307.

| Indicador | a37cca8, cuadros 5558–6070 | e4a612d, cuadros 6620–7421 |
| --- | ---: | ---: |
| Duración en s | 42,955 | 42,694 |
| FPS | 11,943 | 18,785 |
| Mediana en ms | 75,162 | 46,880 |
| p95 / p99 en ms | 143,035 / 201,577 | 92,860 / 130,525 |
| CPU en ms por cuadro | 79,015 | 51,105 |
| MiB de textura repetida por cuadro | 10,737 | 0,100 |
| CPU de texturas en ms por cuadro | 10,448 | 0,117 |
| Muestras de audio perdidas | 480 | 0 |

Se eligió el intervalo de ventanas completas más cercano en duración, con `tools/compare-frames` y `6620:auto`. Ningún cuadro alcanzó el límite de 8,33 ms. Varían el tiempo de espera inicial, el recorrido y el código del traductor. Una sola pasada por versión no aísla el efecto de la caché. La medición del audio excluye el arranque.

En la misma compilación pasaron 664 pruebas Android con cuatro omitidas y 93 sondas PE. Ghost superó la reserva de las 13 capas RGBA32_FLOAT y se detuvo en una textura 3D R11G11B10_FLOAT de 256 × 144 × 64 con acceso UAV. El diagnóstico tardó 2,282 s tras 31,414 s de lanzador. Quedaron estados de cómputo y teselación rechazados, sin imagen jugable. Ambas sesiones volvieron a IDLE con las opciones de lanzamiento restauradas.

### Ghost y cómputo en Adreno, a6b0ea1

La Legion completó 666 pruebas Android con cuatro omitidas y 100 sondas PE. Ghost superó el volumen R11G11B10_FLOAT y solicitó uno R16G16_FLOAT de las mismas dimensiones. Se detuvo tras 330.555.352 instrucciones en 2,140 s, después de 19,645 s de lanzador. El diagnóstico conservó cinco estados gráficos rechazados y dos capturas privadas de cómputo con máscara 0x4000. Ambos programas requieren atómicas y escritura de búferes. Se restauraron las opciones de Steam y se comprobó IDLE.

En otra prueba se ejecutaron 40 casos sintéticos de cómputo, incluidos los controles de subgrupos, lectura y escritura de RG32_FLOAT, formato incompatible e índices fuera de rango. Se usó el binario experimental con las opciones de protección, subgrupos y carga tipada. No se despacharon los shaders capturados.

### Volúmenes flotantes

La prueba de volumen a tamaño real reserva 9 MiB para R16G16_FLOAT. La variante de 17 × 9 × 5 comprueba cada componente tras limpiar una vista UAV completa y copiar filas de paso 256 o 512. Cubre R16, RG16, RGBA16, R32, RG32 y RGBA32 flotantes además de R11G11B10_FLOAT. El caso de muestreo RG16 verifica los dos planos de profundidad. La ruta limita el uso a un nivel y una muestra y mantiene rechazadas las escrituras desde shaders 3D y la limpieza parcial.

### Presión del receptor gráfico de Castlevania en a6b0ea1

Se verificaron entradas XInput y 35.739 presentaciones durante los menús y la carga a 1920 × 1080. A los 549,647 s, el receptor de Black registró 883 recursos vivos y rechazó una textura de 5.592.432 bytes. El uso alcanzaba 1.069.785.168 de 1.073.741.824 bytes. No quedaban texturas en caché ni retiradas y había 4 MiB de transferencias en curso. La solicitud no llegó al controlador. Steam volvió a IDLE con sus opciones restauradas.

El receptor intenta primero recuperar las asignaciones reutilizables. Si una espera puede cubrir la falta de memoria, espera a la GPU. Solo si falla el presupuesto interno permite un reintento con un incremento redondeado a 128 MiB. Conserva al menos 1 GiB de margen según la memoria disponible informada y limita el presupuesto al menor de 2 GiB, la sexta parte de la memoria física considerada por Black y la cuarta parte de la memoria dedicada o la octava de la compartida. Se conserva el máximo de 256 MiB por recurso. `tools/check-memory11` reproduce los contadores de la solicitud y verifica los rechazos por límite, presión y error del controlador.

### Ghost en 1a7bad2 y pruebas aisladas de cómputo

Pasaron 674 pruebas Android con cuatro omitidas y 113 sondas PE. Ghost superó el volumen R16G16_FLOAT y se detuvo en una textura RG32_FLOAT de 960 × 576 con siete niveles y permiso UAV. Fueron 330.584.593 instrucciones en 2,275 s tras 21,332 s de lanzador. Persisten cinco rechazos de estados gráficos. Volvió a IDLE con las opciones originales.

En la Adreno 840 se comprobaron las 37 pruebas de subgrupos con reducciones de coma flotante. El ensayo independiente de búferes ejecutó 256 hilos con 190 registros y comprobó 163.840 bytes. Otro ensayo con reconvergencia máxima y subgrupos de 64 produjo cuatro reservas, 151 elementos seleccionados y 262.144 bytes correctos. Son programas sintéticos. El backend de juego aún no admite todos los enlaces de búferes de Ghost.

### Lecturas escalares en la Legion entre a6b0ea1 y 1a7bad2

Dos series de 23 pares con cuatro calentamientos, invirtiendo el orden de los binarios y expresando ambos cambios sobre a6b0ea1. La mediana de tiempo de `scalar-pointer` bajó 22,2 % y 22,1 %, la variante larga 36,5 % y 36,0 % y el filtro 54,6 % y 54,8 %. La variante triple tardó 0,4 % y 1,2 % más. El recorrido inverso varió entre +0,4 % y −9,7 %, y el filtro PCM dividido entre −0,05 % y +2,8 %. Los contadores de despachos se mantuvieron iguales. Estas mediciones aíslan fragmentos de CPU y no permiten inferir los FPS de una partida.

### Castlevania en 14b109d

El mando abrió una partida nueva en memoria tras la pantalla de brillo. El receptor contó 35.799 presentaciones entre arranque, menú y carga a 1920 × 1080. Se superó el rechazo del presupuesto interno visto en a6b0ea1. Tras 567,735 s y 21.989.615.877 bloques, CreatePixelShader rechazó un parámetro en la carga. Se verificaron IDLE y la restauración de opciones al cerrar. La partida aún no era visible.

A unos 12.885 millones de bloques, el lote de 114 cuadros registró 4.781 invalidaciones y 1.106 completas frente a 10.102 y 1.250 en 119 cuadros de a6b0ea1. Por cuadro bajaron de 84,9 a 41,9 y de 10,5 a 9,7 respectivamente. Se llegó a ese punto en 305,644 s frente a 296,697 s en la pasada anterior. Las mediciones no demuestran que haya bajado el tiempo de carga.

Se reprodujo el rechazo en Mac con una firma de píxel DXBC que declara una entrada uint escalar SV_IsFrontFace sin lecturas. Black valida el índice, tipo, máscara y nombre antes de excluir la entrada sin uso. El shader generó 487 palabras SPIR-V válidas y pasaron las 21 capturas. La lectura activa de ese valor sigue pendiente.

### Ghost y Hades II en 9ab63d2

Pasaron 682 pruebas Android y las 122 sondas x64 de la selección, con cuatro pruebas unitarias omitidas. Ghost superó la textura RG32_FLOAT de 960 × 576 y siete niveles. Se detuvo al crear R32_TYPELESS de 480 × 270 con nueve niveles y permiso UAV tras 330.652.305 instrucciones. El lanzador tardó 48,548 s y Black 2,174 s. Se siguieron rechazando cinco estados gráficos. Se comprobó el retorno a IDLE y la restauración de opciones.

En Hades II se entró en Érebo desde una ranura vacía en memoria a 3040 × 1904, 165 Hz y sin MSAA. El mando desplazó al personaje y a la cámara en ambos sentidos. Después de la ventana de medición se mantuvo X, apareció un efecto a ambos lados del personaje y la magia bajó de 50 a 30. Se pausó y salió sin guardar, se cerró desde el menú y se comprobaron IDLE y opciones restauradas. El PiP de Steam seguía visible.

| Recorrido | Cuadros | Duración | FPS | Mediana | p95 | p99 | CPU por cuadro | Consultas por cuadro | Confirmación media | Audio perdido |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| e4a612d | 6620–7421 | 42,694 s | 18,785 | 46,880 ms | 92,860 ms | 130,525 ms | 51,105 ms | 507,66 | 11,705 ms | 0 |
| 9ab63d2 | 6770–7496 | 42,665 s | 17,040 | 52,517 ms | 97,780 ms | 139,778 ms | 55,594 ms | 1891,31 | 32,244 ms | 2080 de 2048544 |

El intervalo empieza antes del primer movimiento y se empareja por duración mediante `tools/compare-frames`. Ningún cuadro alcanzó los 8,333 ms. Se difirió el 100 % de las presentaciones. El tiempo de confirmación se solapa con trabajo del invitado y no se suma al tiempo de CPU. Las pasadas manuales difieren en las entradas y no aíslan una causa de la regresión. El segundo binario todavía no incluía las lecturas SSE en pares de 5114317.

### Hades II en Érebo con 4007255

El ejecutable ARM64 de laboratorio se compiló con el código de `4007255` y el receptor DroidDeck Black instalado corresponde a `c43f261`. El receptor por sí solo no inicia la partida. Se usó el lanzamiento autorizado de Steam, la ruta D3D12 de Black y el modo de espera cooperativo. El primer intento con el ejecutable de `c43f261` acabó antes de presentar una imagen. Faltaba exponer la respuesta ya existente de `NtSetInformationThread` en la resolución dinámica. La sonda `nt-memory` pasó de devolver `0x24` a `0x4e544d45` en la Mac y en Android tras restaurarla. El método sigue devolviendo `STATUS_NOT_IMPLEMENTED`.

El segundo intento entró en Érebo desde una ranura vacía en memoria, a 3040 × 1904 con modo solicitado de 165 Hz y MSAA desactivado. Se enviaron botones de mando desde Android y movimientos del stick virtual desde la pantalla táctil. Se desplazaron el personaje y la cámara en ambos sentidos. Al mantener X dos veces, la magia bajó de 50 a 30 y luego a 10. La ventana flotante de Steam tapaba parte de la esquina inferior derecha. Se pausó, se salió sin guardar y se cerró desde el menú. El proceso devolvió cero tras 392,278 s de VM, incluidos menús y carga. Se verificaron las opciones restauradas, IDLE e Inicio. La batería pasó de 38,9 a 42,9 °C y el estado térmico al cierre fue 0.

| Intervalo en partida | Cuadros | Duración | FPS | Mediana | p95 | p99 | CPU por cuadro | Audio perdido |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Movimiento espaciado, 9ab63d2 | 6770–7496 | 42,665 s | 17,040 | 52,517 ms | 97,780 ms | 139,778 ms | 55,594 ms | 0,102 % |
| Movimiento espaciado, 4007255 | 6381–7042 | 42,876 s | 15,440 | 58,285 ms | 115,495 ms | 249,704 ms | 63,162 ms | 0 % |
| Cambios de dirección repetidos, 4007255 | 5585–5921 | 41,130 s | 8,194 | 114,940 ms | 174,683 ms | 417,257 ms | 119,896 ms | 0,200 % |
| Efectos de magia, 4007255 | 7211–7365 | 14,344 s | 10,806 | 68,811 ms | 208,380 ms | 298,842 ms | 89,998 ms | 0,357 % |

Se midieron intervalos de presentación de Black. La pantalla puede mostrar menos imágenes distintas. Ningún intervalo cumplió el presupuesto de 8,333 ms. La reducción observada de 9,39 % entre las dos pasadas de movimiento espaciado incluye diferencias de recorrido, entradas y temperatura. Las otras dos ventanas sólo tienen medición en la versión nueva.

El tiempo de CPU de ejecución de comandos gráficos bajó de 2,551 a 1,250 ms por cuadro y el envío de geometría de 1,482 a 0,628 MiB. La fracción de CPU del hilo invitado 15 subió de 29,56 % a 36,83 % y alcanzó 44,63 % con desplazamiento continuo. La compilación JIT promedió 0,001 ms por cuadro en la nueva pasada comparable. Los conflictos entre enlaces representaron 16,56 % de las salidas muestreadas frente a 6,04 % en la anterior. En el hilo 12, 85 invalidaciones completas coincidieron con el retorno de `SetupDiGetDeviceInterfaceDetailW`. Su coste en la partida queda por aislar.

Para repetir con el receptor de laboratorio, una sesión autorizada y el dispositivo libre, usar el ciclo con exclusión mutua. Las dos direcciones del recorrido espaciado se mantuvieron unos tres segundos cada una y se separaron unos 21 segundos. Para el tramo continuo se alternaron 16 desplazamientos. La selección de intervalos se debe ajustar a cada registro.

```sh
BLACK_TEST_CRT="$PWD/.local/vcredist" BLACK_DISPLAY_MODE=3040x1904@165 \
  BLACK_LAB_COOPERATIVE12=1 BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1 \
  BLACK_TEST_TRACE=1 BLACK_GUEST_DEBUG=1 BLACK_MAX_BLOCKS=90000000000 \
  BLACK_PROBE_D3D12=1 BLACK_EXPERIMENTAL_D3D12=1 BLACK_OFFSCREEN=0 \
  tools/legion-cycle "$SERIAL" hades --display --wait-idle --game-args hades=/MSAA=false --seconds 900
tools/compare-frames --baseline "$ANTERIOR" 6770:7496 --candidate "$ACTUAL" 6381:auto
for frames in 6381:7042 5585:5921 7211:7365; do
  tools/frame-stats --pacing --threads --jit --frames "$frames" "$ACTUAL"
done
```

## Tiempo de GPU de Hades II y compresión de destinos

17 de diciembre de 2026. Hades II en Érebo, al comienzo de una partida nueva, a 3040 × 1904 y 165 Hz, sin MSAA. La escena se comprobó con capturas en cada pasada. Cada valor resume 2.400 cuadros.

Con `BLACK_GPU_STATS=1`, cada pase emite también `compat gpu_gap`. Esa línea da el tiempo de GPU previo al pase y lo grabado en ese intervalo: barreras, uniones de etapas, transiciones de imagen, copias, despachos y limpiezas. La línea con `pass=0` cubre el resto del lote. Los huecos y los pases suman `gpu_ns`, y `tools/check-gpu-time` lo comprueba. Cada destino de color o profundidad de al menos 65.536 píxeles emite `compat gpu_image` con el formato DXGI, el formato de Vulkan, el uso y las opciones de creación.

En Hades II los 24 pases ocupan todo el tiempo de GPU: los huecos suman 0,013 ms por cuadro. Las barreras no limitaban. Los destinos de color del juego son `B8G8R8A8_TYPELESS` y `R16G16B16A16_TYPELESS`, y se creaban con `VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT` sin lista de formatos. Ahora `create_image12` agrega `VkImageFormatListCreateInfo` con los miembros de la familia DXGI que acepta `compatible_view12`. Con Vulkan 1.2 o superior la lista está activa. `BLACK_FORMAT_LIST12=0` la desactiva.

| Pasada | FPS | ms por cuadro | GPU media por cuadro |
| --- | --- | --- | --- |
| Sin lista (cuatro pasadas) | 108,5–110,3 | 9,07–9,21 | 8,85 ms |
| Con lista | 120,3 | 8,31 | 7,58 ms |
| Con lista, repetición | 123,3 | 8,11 | 7,63 ms |

La mejora se concentra en los pases a resolución completa. El pase 1 pasó de 1,57 a 1,30 ms y el 12, de 0,72 a 0,49 ms. Esto es compatible con que el controlador de Adreno conserve la compresión UBWC cuando conoce todos los formatos de vista, aunque esa compresión no se midió directamente. También se probó una lista en la imagen compartida de presentación. No cambió el último pase, que siguió en unos 0,65 ms, y se descartó.

### Contenido de los pases y caminos descartados

Con `BLACK_GPU_STATS=1`, cada línea `compat gpu_pass` informa también los dibujos del pase y cuántos de ellos prueban o escriben profundidad o stencil. Incluye además cuántos dibujos usan todavía el pipeline de bibliotecas sin optimizar y los vértices emitidos. En Hades II, a 3040 × 1904 y con la lista de formatos, la GPU tarda unos 7,6 ms por cuadro, repartidos así:

- seis pases de sprites, de 36 a 317 dibujos: 3,8 ms;
- seis pases de un solo dibujo a pantalla completa (posproceso y composición final): unos 2,6 ms, entre 0,27 y 0,68 ms cada uno;
- el resto, pases pequeños.

Solo los cuatro primeros pases escriben profundidad. Ningún dibujo usa el pipeline sin optimizar.

Se midieron otras tres opciones, sin mejora:

| Prueba | FPS | GPU media por cuadro |
| --- | --- | --- |
| `BLACK_TILE_READ12`, `COPY12`, `DEPTH12` y `SCOPE12` juntos | 114,9 | 8,2 ms (40 pases) |
| Guardado `VK_ATTACHMENT_STORE_OP_NONE` de la profundidad en pases sin escritura, con corte de pase ante un dibujo que escribe | 120,6 | 7,57 ms |
| Lista de formatos en la imagen de presentación | 123,3 | 7,63 ms |

El guardado `NONE` se aplicó en todos los pases de solo prueba, pero no redujo el tiempo de GPU, así que se retiró. Las tres pasadas se comprobaron con capturas en la partida.

Cada línea `compat gpu_pass` incluye además los cuatro primeros bytes del PSO del primer y del último dibujo (`pso_first`, `pso_last`) y el número de cambios de PSO (`psos`). Con `BLACK_SHADER_DUMP12=1`, `tools/steam-test` guarda el SPIR-V de cada PSO nuevo en `shaders/` dentro del directorio del ciclo. En Hades II, las copias a pantalla completa (un muestreo y una escritura) ocupan cinco pases, que suman unos 1,6 ms, y el sombreador de sprites, unos 2,5 ms. El pase 1 es un prepase de profundidad con descarte por alfa. La traducción no añade cálculo apreciable: el costo es de relleno y ancho de banda a 3040 × 1904.

El driver de Adreno decide por pase entre renderizado por mosaicos (GMEM) y renderizado directo a memoria (FlexRender). Dos pruebas muestran que esa elección ya es buena:

| Prueba | FPS | GPU mediana por cuadro | Pase final |
| --- | --- | --- | --- |
| Referencia (contadores activos) | 122,9 | 8,03 ms | 0,59 ms |
| Borrar el búfer trasero `FLIP_DISCARD` en vez de cargarlo | 112,5 | 8,58 ms | 1,05 ms |
| `VK_QCOM_tile_shading` en todos los pases dinámicos (TBDR forzado) | 104,1 | 9,19 ms | 1,04 ms |

Que el borrado cueste más que la carga indica que el pase final se renderiza directo a memoria. Con mosaicos forzados, las copias ganan unos 0,02 ms cada una, pero los pases pequeños pasan de 0,01–0,06 ms a 0,04–0,23 ms. Ambos cambios se retiraron.

## Pruebas históricas de compatibilidad en la Legion

| Juego | Última prueba física documentada | Siguiente comprobación |
| --- | --- | --- |
| Hades II | En Érebo se verificaron movimiento, cámara, magia, pausa y salida con mando. La versión `4007255` dio 15,44 FPS con movimiento espaciado y 8,19 FPS con cambios continuos a 3040 × 1904, sin MSAA. | Aislar las invalidaciones de enlaces y el coste de CPU con la misma secuencia de entradas. |
| Castlevania Belmont’s Curse | El mando permitió elegir idioma, ajustar el brillo e iniciar partida. La carga se interrumpió al crear un shader de píxeles. | El caso de `SV_IsFrontFace` pasó en Mac. Falta llegar al primer nivel y comprobar movimiento y controles. |
| Ghost of Tsushima | El arranque se interrumpió en `WinHttpOpen` antes de producir una imagen del juego. | Black ya admite abrir la sesión HTTP localmente. El envío de solicitudes devuelve error de conexión. Falta comprobar el siguiente paso del arranque, la imagen y los controles. |
