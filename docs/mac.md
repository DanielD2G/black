# Pruebas en Apple Silicon

El ejecutable de macOS usa el mismo cargador PE, generador de código ARM64, funciones de Windows y traductores de Direct3D que la consola de Android. Para probar la salida Vulkan en Apple Silicon se enlaza MoltenVK localmente. La compilación normal de Cargo en Mac sigue funcionando sin Vulkan. La compilación de Android usa el controlador Vulkan del dispositivo.

Se necesitan Rust estable, MinGW-w64, Python 3.9 o posterior y los archivos de desarrollo de Vulkan. Por defecto se buscan `libMoltenVK.dylib` en el emulador del SDK de Android y `vulkan/vulkan.h` en el NDK 27.3.13750724. Para otras instalaciones, indicar los directorios que contienen esos archivos en `BLACK_MOLTENVK_DIR` y `BLACK_VULKAN_HEADERS`.

```sh
tools/check-all
tools/mac-probes
tools/mac-probes --list
tools/mac-probes cube11 samplecube stage11
tools/mac-probes --reuse-pe -v present11modern surfaces12swap
tools/mac-build --test
tools/mac-build --lint
```

`tools/check-all` pasa todas las comprobaciones que no necesitan la tablet: lints de Mac y Android, compilación para ambos, pruebas de las herramientas, unitarias en release, sondas y partidas guardadas. Reparte el trabajo y tarda unos ocho minutos si hay que recompilar. Cada una deja su registro en `target/check/`. Con nombres (`tools/check-all unit probes`) pasa solo esas. Antes de unir un cambio a la base común tienen que pasar las ocho.

`tools/mac-probes` compila Black y los PE de prueba. Después de cambiar Rust o el código nativo se pueden reutilizar los PE con `--reuse-pe`, que solo compila los nuevos y aquellos cuyas fuentes cambiaron. Para ejecutar una prueba directamente se puede usar `BLACK_OFFSCREEN=1 target/mac/release/black target/present11.exe`. El JIT ejecuta código en el propio proceso. Usar solo programas de confianza.

## Resultados del 12 de diciembre de 2026

En un M3 Pro pasaron 30 casos normales, seis fuera de pantalla y 11 que debían devolver un error concreto. El muestreo de las seis caras de un cubo comprobó 24.576 píxeles. Las dos variantes de presentación de Direct3D 11 completaron 1.800 cuadros cada una. Se comprobaron copias, vistas y borrado en superficies auxiliares de Direct3D 12 junto a la cadena de presentación. Estas pruebas miden funciones del traductor con programas sintéticos.

Una prueba de carga de UnityPlayer devolvió `0x2a`. El ejecutable de Castlevania llegó a la solicitud de apertura de Steam tras 146.985.332 instrucciones x64 en esta copia local. La prueba de macOS carece de integración con Steam, ventana interactiva y entrada de mandos físicos. Los resultados de presentación, controles y rendimiento en Android se registran [por separado](legion.md).

## Ciclo de compilación para Android

`tools/android-build --iterate` compila localmente para Android. El perfil incremental mantiene el nivel de optimización de release, usa 64 unidades de código y desactiva LTO. En cuatro recompilaciones tras editar el dibujo y el estado de Direct3D 11, la mediana en la Mac fue de 1,85 s con este perfil y 9,36 s con release. Es tiempo de compilación. Para medir el código en ejecución se usa release. El bucle de pruebas con Steam solo activa el perfil incremental con `BLACK_TEST_LOOP=1 BLACK_TEST_INCREMENTAL=1` y sin `BLACK_PROFILE=1`.

## Shaders de los archivos locales

```sh
tools/check-embedded-shaders .local/UnityPlayer.dll .local/ghost.exe
tools/check-embedded-shaders --blit .local/UnityPlayer.dll .local/ghost.exe
tools/check-copies
```

El primer comando busca contenedores DXBC en los archivos, compila los programas de vértices y píxeles y valida el SPIR-V con la utilidad del NDK. Informa los fallos de traducción, las combinaciones que se pueden enlazar y el número de programas de otras etapas. El resultado solo cubre los contenedores detectables en esos archivos. Los datos comprimidos y los paquetes externos quedan fuera.

Con `--blit` los archivos deben estar en `.local/`. Se seleccionan pares compatibles con dos atributos POSITION y TEXCOORD, una textura 2D o un arreglo de texturas 2D en t0 y un sampler en s0. La prueba presupone que copian una textura sin alterar los colores. Un programa x64 de prueba lee los shaders directamente del archivo mediante las funciones de Windows y dibuja dos triángulos texturados en 64 × 64 píxeles a través de Direct3D 11. El programa compara cada píxel con el color esperado. Un efecto de color o de coordenadas puede incumplir esa expectativa aunque el programa de GPU sea válido. El directorio temporal contiene solo el ejecutable de prueba y las posiciones de los shaders en los archivos originales.

En la primera comprobación del 12 de diciembre de 2026 se validaron cuatro de los seis shaders gráficos integrados en UnityPlayer y los seis de Ghost of Tsushima. Los dos programas de cómputo de Unity se contaron por separado. Cuatro combinaciones de Unity y una de Ghost reprodujeron los 20.480 píxeles esperados en total. Hades II no contenía ningún contenedor reconocible en el ejecutable inspeccionado. Estas pruebas usan un patrón propio y no representan un cuadro de los juegos.

La suite completa llegó a 60 pruebas de Windows y 18 módulos SPIR-V validados, incluidas operaciones de máscaras, redondeo y muestreo con metadatos extendidos. `render12-draw` comprobó 72.704 píxeles entre dos superficies auxiliares y la imagen de presentación. La lectura de superficies desde shaders y varios destinos de salida simultáneos siguen pendientes.

`tools/check-copies` mide 64 copias RGBA8 de 256 × 256 entre tres imágenes y una lectura final sincronizada. Usa el contador de alta resolución dentro del programa x64. Alterna las rutas durante diez tandas después de un calentamiento, con verificación de todos los píxeles fuera del intervalo. En el M3 Pro la mediana de la última ronda fue de 2,055 ms en la GPU y 13,888 ms con una textura intermedia de CPU. En una ronda anterior fueron 2,235 ms y 18,804 ms. Las cifras incluyen sincronización y dependen de la carga del equipo.

## Cambios de programa y texturas en capas

La segunda ronda del 12 de diciembre de 2026 pasó las 64 pruebas de Windows y validó 21 módulos SPIR-V. Black mantiene las referencias a los shaders y al formato de entrada mientras están vinculados. La caché de Vulkan distingue las variantes de dibujo y sus descriptores, con un límite de 4.096 variantes. La liberación de los objetos utilizados por la GPU espera a que termine el trabajo en curso.

- `switch11` alternó programas y formatos durante 384 dibujos y verificó 4.096 píxeles.
- `churn11` añadió 256 ciclos de creación y liberación de programas de píxel con ocho lecturas intermedias. Verificó los 4.096 píxeles finales.
- `array11` y `array11implicit` comprobaron 98.304 píxeles entre los dos. Se admiten vistas explícitas e implícitas de arreglos 2D, hasta 2.048 capas según el dispositivo. El muestreo puede elegir una capa distinta de cero. El destino de dibujo sigue limitado a una capa.

Con `--blit` se validaron los seis shaders gráficos detectados en UnityPlayer y los seis de Ghost. Siete combinaciones de Unity y una de Ghost reprodujeron los 32.768 píxeles esperados. Los otros cuatro shaders de píxel de Ghost solo se validaron en SPIR-V. Faltan los dos programas de cómputo de Unity. Los archivos comerciales quedan fuera de Git.

## Traducción de copias y rellenos cortos

Black reconoce `MOV ECX, inmediato` seguido de `REP MOVS` o `REP STOS` de 1 a 64 bytes en el mismo bloque. Genera el cuerpo ARM64 una vez por tamaño y operación. La caché conserva el peso de los bloques originales al fusionarlos. Los destinos ejecutables, solapamientos que cambian el resultado de una copia hacia adelante y posibles conflictos de permisos pasan por el manejo general. La referencia `--compare-stores` mantiene separadas las escrituras.

Se alternaron 12 ejecuciones por versión en un M3 Pro después de un calentamiento, con `BLACK_EXPERIMENTAL_AVX=1`, `BLACK_OFFSCREEN=1`, `BLACK_GAME_ROOT` y `BLACK_GAME_EXE` apuntando a las copias locales. Se midió la mediana de `elapsed_us` hasta la petición de Steam. La referencia usa el traductor anterior a la fusión. En esta tanda cada par alcanzó la misma petición con el mismo número de instrucciones x64 e importaciones.

| Ejecutable | Antes | Después | Retornos al host antes y después | Mapeos JIT antes y después |
|---|---:|---:|---:|---:|
| Castlevania | 118,44 ms | 118,94 ms | 3.581 → 3.579 | 71 → 71 |
| Ghost of Tsushima | 90,14 ms | 82,43 ms | 116.149 → 62.505 | 553 → 708 |
| Hades II | 83,81 ms | 84,11 ms | 2.733 → 2.731 | 52 → 52 |

El arranque de Ghost mejoró un 8,5 % a costa de más mapeos. La primera variante sin ajuste de caché y agrupación tardaba 104 ms y hacía 1.114 mapeos. En Castlevania y Hades II los intervalos se superponen. Los tiempos solo cubren el tramo local de arranque y dependen de la carga de la Mac.

Con `--compare-stores`, ocho ejecuciones por juego coincidieron con el reloj reproducido. Castlevania y Hades II alcanzaron la solicitud de Steam. En Ghost la comparación termina antes, en el límite de hilos del banco de pruebas. El arranque normal sí llegó a `SteamAPI_RestartAppIfNecessary`. Con reloj real puede variar la cantidad de iteraciones. Para repetir la prueba sintética sin instalar juegos, usar `tools/check-startup` y ejecutar lo siguiente desde la raíz del repositorio.

```sh
(cd target/startup && BLACK_GAME_ROOT="$PWD" BLACK_GAME_EXE=startup.exe ../release/black --compare-stores startup.exe)
(cd target/startup && BLACK_GAME_ROOT="$PWD" BLACK_GAME_EXE=steady.exe ../release/black --compare-stores steady.exe)
```

## Dibujo por instancias

Direct3D 11 y 12 comparten la selección de atributos por vértice y por instancia en Vulkan. Se admite un registro por instancia. Según la [especificación de Direct3D, sección 8.4.2](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm), el identificador de la primera instancia es cero. Se aplica el desplazamiento inicial al leer cada búfer de instancias. Una llamada a `DrawInstanced` o `DrawIndexedInstanced` genera una sola orden de dibujo. Las llamadas independientes del juego se conservan por separado. La prueba se ejecuta en el proceso local con Vulkan. El receptor externo de Direct3D 12 sigue limitado a una instancia por dibujo.

`instance11` verifica 4.096 píxeles con dos vistas, una base de índice negativa y desplazamientos de instancia distintos de cero. `instance12` verifica 36.864 píxeles en tres cuadros con cambios de programa y de desplazamiento. Tres casos adicionales comprueban el rechazo de lecturas fuera del rango y desbordamientos. La suite pasó 69 de 69 pruebas de Windows y validó 24 módulos SPIR-V.

```sh
tools/mac-probes instance11 instance11-oob instance11-overflow instance12 instance12-oob
tools/check-instances
```

`tools/check-instances` dibuja una cuadrícula de 64 × 64 en el M3 Pro. Cada cuadrado tiene su propia posición y color. Se calienta el programa gráfico y se cronometra desde la primera llamada hasta la lectura sincronizada. Después se verifica cada píxel. Las medianas de 12 mediciones por configuración en orden rotativo fueron 4,352 ms con 4.096 llamadas de una instancia, 0,633 ms con 64 llamadas de 64 instancias y 0,579 ms con una llamada de 4.096 instancias. Las tres variantes usan el mismo traductor. Esta medición compara formas de enviar la misma geometría desde Windows.

## Instrucciones vectoriales

El emisor usa NEON para replicar un elemento o la mitad de un registro y para ampliar enteros con signo o sin él. Las pruebas cubren lecturas en los últimos bytes de una región, destino idéntico al origen y preservación o limpieza de la mitad superior según la codificación SSE o VEX. El recuento estático de instrucciones que se pueden emitir sumó 205 en Ghost, 21 en UnityPlayer, 14 en GameAssembly y cuatro en Hades II. Este recuento recorre las funciones del PE. No mide frecuencia de ejecución.

`tools/mac-probes lanes` ejecuta un bucle x64 de un millón de iteraciones sobre ocho elementos, con resultado `0x449addc0`. Las ocho corridas de `target/mac/release/black --compare-stores target/lanes.exe` coincidieron tras 9.000.011 instrucciones. La mediana de 12 ejecuciones normales tras un calentamiento fue de 4,738 ms en la Mac. La suite alcanzó 70 de 70 pruebas de Windows.

## Prueba aislada de Unity e IL2CPP

```sh
tools/mac-probes baselib
tools/check-engine .local
```

La primera orden compila una prueba propia de semáforos y necesita la utilidad `x86_64-w64-mingw32-dlltool` de MinGW. Dos hilos invitados se intercambian 512 señales de ida y vuelta. La prueba incluye espera sin límite, espera con tiempo máximo, consulta inmediata, liberación de varios permisos y cesión del turno. Con ella pasaron 71 de 71 pruebas de Windows.

La segunda orden necesita `UnityPlayer.dll` y `GameAssembly.dll` x64 en el directorio indicado. Solo debe usarse con bibliotecas locales de confianza. Prepara una carpeta temporal, incluye `baselib.dll` si está disponible y la elimina al terminar. Black da prioridad a la biblioteca de Windows que acompaña al programa. Cuando falta, implementa las operaciones de semáforos y de identificación y cesión del hilo con el planificador de Black. La prueba no necesita una sesión de Steam.

En las bibliotecas locales de Castlevania, el programa x64 completó ambas inicializaciones de DLL, localizó `UnityMain` y las exportaciones de IL2CPP, llamó a `il2cpp_alloc` para tres bloques de 13, 4.097 y 65.536 bytes, verificó su contenido y usó `il2cpp_free`. Las llamadas a `FreeLibrary` también terminaron correctamente. El resultado fue `0x424c4143`. Las ocho ejecuciones de control coincidieron en 1.268.721 instrucciones traducidas con 14 lecturas de reloj reproducidas. La prueba no invoca `UnityMain` ni `il2cpp_init`. El inicio de la escena, los recursos del juego, los gráficos y los mandos requieren pruebas adicionales.

## Cómputo de Direct3D 11

```sh
tools/check-shaders
tools/mac-probes compute11
tools/check-embedded-shaders --blit .local/UnityPlayer.dll .local/ghost.exe
tools/check-embedded-compute --scan .local/UnityPlayer.dll
for n in 1 2 3 4; do
    tools/check-embedded-compute --levels "$n" .local/UnityPlayer.dll
done
tools/check-embedded-compute --batch 64 .local/UnityPlayer.dll
```

Black traduce programas de cómputo DXBC 5.0 a SPIR-V. Implementa grupos de hilos, condiciones y selección por casos, memoria compartida de elementos de 32 bits y sincronización del grupo. Los accesos directos mediante el índice local lineal evitan la comprobación por hilo si el arreglo cubre el grupo completo. El compilador conserva la comprobación para otros índices y rechaza barreras posteriores a una salida potencialmente divergente.

Las escrituras usan vistas de acceso desordenado (UAV) de un nivel RGBA8 UNORM en texturas 2D o 3D. En los volúmenes se requiere el nivel entero y cortes contiguos. Las vistas de lectura pueden usar otros niveles de la misma textura. La implementación controla solapamientos y conserva los objetos mientras Vulkan los usa. El código actual requiere que estén vinculados todos los recursos declarados y que la GPU admita el tamaño de grupo. Quedan fuera, entre otros, los búferes de escritura, las operaciones atómicas y los programas de cómputo DXIL.

La prueba propia `compute11` hace 12 despachos sobre dos niveles de texturas 2D y 3D y compara exactamente 19.712 texeles, incluida la zona que queda sin escribir. Funciona sin archivos de juegos. En la Mac pasaron las 72 pruebas de Windows y los 28 programas SPIR-V para Vulkan 1.0. La comprobación de dibujo con programas integrados en Unity y Ghost mantuvo los 32.768 píxeles esperados.

La prueba opcional busca programas de generación de mipmaps en un archivo local. Comprueba las declaraciones de recursos y extrae las posiciones iniciales de muestreo para cada combinación de paridad. Un programa x64 lee los dos programas encontrados en la copia de UnityPlayer de Castlevania. Ejecuta grupos de 8 × 8 × 1 y 8 × 8 × 8 sobre patrones RGBA8 propios. La referencia en CPU calcula los filtros por eje sin cuantizar los resultados intermedios. En las cuatro paridades 2D y ocho paridades 3D se verificaron 40.160 texeles por configuración, con un máximo de un nivel de diferencia por canal. Las salidas no solicitadas debían quedar exactamente a cero. Pasaron las 48 combinaciones de paridad y cantidad de niveles en el M3 Pro. La prueba no carga una escena del juego.

Con `--batch 64` se calienta una vez la GPU antes de empezar a contar. El intervalo por paridad incluye 64 despachos, las copias de los cuatro niveles y su lectura sincronizada. La comparación en CPU queda fuera. Se alternaron tres variantes durante 38 rondas después de una inicial. Las cifras son medianas por ejecución completa en la Mac.

| Variante | 2D, 256 despachos | 3D, 512 despachos |
|---|---:|---:|
| Comprobación en cada acceso | 10,082 ms | 19,523 ms |
| Índice local acotado | 10,081 ms | 19,341 ms |
| Índice acotado y transiciones de imagen diferidas | 9,968 ms | 20,336 ms |

Se conservó la segunda variante. Reduce el programa de 6.068 a 5.744 palabras en 2D y de 11.651 a 11.327 en 3D. Las diferencias de tiempo con la primera variante son pequeñas frente a la dispersión. Se descartó diferir transiciones por el costo en 3D. Estas medidas corresponden a una carga de cómputo aislada en la Mac. Falta repetir la validación en Android.

## Resto y pila x87

En el barrido estático del ejecutable de Ghost of Tsushima se encontraron 446 apariciones de `FPREM`. Black conserva los diez bytes de cada registro de la pila x87 por hilo. Emite directamente los cambios de posición y liberación de registros en AArch64. Para las cargas, las escrituras y el cálculo del resto, el bloque generado llama a una rutina ARM64 propia sin pasar por el despachador. La rutina calcula el resto y los bits de cociente con enteros de hasta 128 bits. También permite repetir la [reducción parcial de FPREM](https://www.felixcloutier.com/x86/fprem) cuando sigue activo el indicador C2.

```sh
cargo test --release --locked --all-features --lib x87
BLACK_COVERAGE=.local/ghost.exe cargo test --release --locked --all-features --lib arm::coverage::measure -- --ignored --nocapture
tools/mac-probes x87
target/mac/release/black --compare-stores target/x87.exe
```

En la misma copia local, el emisor aceptó 3.623.745 de 3.655.112 instrucciones examinadas (99,14 %), frente a 3.621.069. Los rangos de código aceptados por completo pasaron de 58.120 a 58.564 de 58.888. El barrido usa las entradas de la tabla de excepciones y excluye los rangos cuya decodificación resulta inválida. Tampoco suma las instrucciones de cadenas que se resuelven por otras rutas. Es una prueba de generación de código. No indica qué instrucciones se alcanzan, si su resultado es correcto en el juego ni cuánto falta para jugar.

El programa x64 propio `x87` calcula un millón de restos de la forma `(2^63 + i) % 2^63` para valores de `i` entre un millón y uno. Combina los bits de los resultados en una suma de control que debe valer `0xf3bcb34f7129e6a8`. En el M3 Pro se alternaron tres variantes durante 48 rondas medidas después de un calentamiento. La mediana de `elapsed_us` bajó de 21,965 a 20,180 ms al emitir directamente las operaciones de pila, una reducción del 8,1 % en esa carga. Emitir también las transferencias de 80 bits directamente dio 20,357 ms y se descartó. Falta medir en la Legion.

El soporte x87 sigue siendo parcial. Las transferencias de datos admitidas son `FLD` y `FSTP` de memoria en precisión extendida. Las excepciones sin máscara detienen el programa en Black. La prueba cubre también ceros con signo, subnormales, infinitos, errores de pila, acceso inválido a memoria y restauración del contexto.

## Muestreo y constantes en Direct3D 12

Black asocia los registros del shader a la firma raíz al crear el pipeline. Al grabar un dibujo guarda la dirección de cada tabla y una copia de las constantes de raíz que utiliza. Al ejecutar la lista vuelve a comprobar el heap y lee las vistas. De ese modo ve las correcciones que el programa haya hecho entre `Close` y `ExecuteCommandLists`. Las transiciones invalidan las lecturas guardadas. Los datos de constantes que cambian durante un lote usan desplazamientos dinámicos en páginas Vulkan de 1 MiB.

```sh
tools/mac-probes sample12-static sample12-heap sample12-cbv sample12-root-cbv sample12-root-values sample12-mixed sample12-state sample12-stale sample12-expired-heap
tools/check-shaders
tools/check-embedded-shaders --blit12 .local/ghost.exe .local/UnityPlayer.dll
tools/check-embedded-shaders --passes12 .local/ghost.exe .local/UnityPlayer.dll
tools/mac-probes sample12-passes
target/mac/release/black --compare-stores target/sample12-passes.exe
tools/check-sampling12 --draws 512
tools/check-sampling12 --draws 2048
```

Los archivos comerciales indicados en las pruebas de shaders se leen solo desde el directorio local. El programa Windows de prueba carga los shaders originales y usa geometría, constantes y texturas propias. La selección de la referencia depende de la firma y de las operaciones del shader. Cada combinación se comprueba sobre 64 × 64 píxeles con lectura de la GPU. La corrección de gamma permite una unidad de diferencia en cada canal RGB de ocho bits y exige alfa exacto.

En el M3 Pro pasaron las cinco combinaciones compatibles encontradas en el ejecutable local de Ghost of Tsushima. Se comprobaron color constante, contorno, copia y dos variantes de corrección de gamma, con 20.480 píxeles en total. En UnityPlayer se comprobaron seis combinaciones 2D con 24.576 píxeles. La séptima utiliza un arreglo de texturas y sigue cubierta solo por Direct3D 11. Estas pruebas no ejecutan el bucle del juego ni miden su rendimiento.

Con `--passes12` se repitieron las once combinaciones en una imagen intermedia BGRA8 sin tipo con vistas de lectura y dibujo UNORM. Tras la barrera se cambia el heap de descriptores y el shader de la segunda pasada lee esa imagen para componer el destino RGBA8. Solo se copia el resultado final a memoria de CPU. Pasaron las once comparaciones. El programa sintético `sample12-passes` reutiliza ambos destinos durante ocho cuadros e intercambia las mitades de la imagen en cada cuadro para detectar datos atrasados. Comprobó 32.768 píxeles y devolvió `0xe0008000` en las ocho ejecuciones de comparación.

La grabación de comandos de la lista activa usa una referencia de solo lectura a la memoria invitada. Esto permite mantener los enlaces entre bloques de código traducido. Con 512 dibujos que alternan dos tablas, `BLACK_PROFILE=1` registró 73 invalidaciones por llamadas externas frente a las 2.154 de la ruta inicial. La traza detallada de API sigue pasando por el despachador general.

Medianas en ms sobre 24 rondas alternadas por variante tras un calentamiento en el M3 Pro. Ambas versiones usan las mismas tablas compactas y los mismos programas x64. Cada muestra comprueba los 4.096 píxeles. El total se mide desde la grabación del primer dibujo hasta el retorno de `Map` tras el envío, la copia y la espera. La comprobación de los píxeles queda fuera del intervalo.

| Dibujos | Muestreador | Grabación inicial | Grabación directa | Total inicial | Total directo |
| ---: | --- | ---: | ---: | ---: | ---: |
| 512 | Estático | 0,885 | 0,153 | 1,700 | 0,974 |
| 512 | Tabla | 1,301 | 0,194 | 2,447 | 1,097 |
| 2.048 | Estático | 3,592 | 0,565 | 5,830 | 2,951 |
| 2.048 | Tabla | 5,134 | 0,722 | 7,574 | 3,158 |

El alcance actual es una textura 2D por vista, con un nivel en RGBA8 o BGRA8, muestreador estático o por tabla y búferes de constantes en memoria de subida o constantes de raíz. El límite de uniformes dinámicos depende del dispositivo. La [presentación entre procesos](#presentación-de-direct3d-12-entre-procesos) admite texturas cargadas desde memoria del invitado. Queda medir en la Legion y verificar presentación y controles en cada juego.

## Cómputo de Direct3D 12

`CreateComputePipelineState` usa el traductor de DXBC 5.0 de Black. Los registros de cómputo se resuelven contra la firma de `SetComputeRootSignature`, independientemente de la firma gráfica de la misma lista. `Dispatch` conserva los valores de raíz y las direcciones de las tablas. Las vistas se leen al ejecutar la lista. Se comprueban las dimensiones, el tipo de vista, el formato, el estado y la vigencia de los recursos. La implementación acepta listas DIRECT y COMPUTE, con una única cola Vulkan por dispositivo.

```sh
tools/mac-probes compute12 compute12-queue compute12-state compute12-stale sample12-filter features12
target/mac/release/black --compare-stores target/sample12-filter.exe
tools/check-embedded-compute --d3d12 --batch 64 .local/UnityPlayer.dll
tools/check-embedded-shaders --filter12 .local/ghost.exe .local/UnityPlayer.dll
tools/check-sampling12 --dispatches 512
```

En el M3 Pro se comprobaron los siguientes resultados fuera de pantalla.

- El shader sintético con memoria compartida escribió 4.096 píxeles en ambas clases de lista. Una textura en estado de copia y una vista de un recurso liberado provocaron los errores previstos.
- El programa de cómputo 2D de Unity generó hasta cuatro imágenes RGBA8 por despacho. Para cada valor de `--levels` entre 1 y 4 se contrastaron 2.720 texeles en cuatro combinaciones de tamaños pares e impares. Se permite una unidad de diferencia por canal en los niveles solicitados. Los demás niveles deben permanecer a cero. El programa solo usa las copias locales del usuario.
- En `--filter12` se dibuja sobre un destino BGRA8 sin tipo. Un shader de prueba lee la vista BGRA8 UNORM e intercambia rojo y azul en una segunda textura RGBA8. El dibujo final lee esa textura sin una copia previa a CPU. Se comprueba que el cambio de firma de cómputo conserve la tabla de dibujo. Pasaron 5 combinaciones del ejecutable de Ghost of Tsushima y 6 de UnityPlayer, con 45.056 píxeles finales en total. La variante sintética `sample12-filter` altera la imagen durante ocho cuadros y devolvió `0xe0008000` en ocho ejecuciones comparadas.

Las barreras de escritura sobre una textura se aplican en el siguiente acceso a esa imagen. Las escrituras sucesivas que conservan la disposición GENERAL comparten una barrera de memoria por despacho. Los conjuntos de descriptores ya validados se reutilizan mientras siga siendo válida la identidad de los recursos.

Se intercalaron 72 muestras por variante y tipo de lista en orden pseudoaleatorio tras un calentamiento. Cada programa x64 midió 512 despachos de 64 × 64 con barreras, copia, envío, espera y mapeo de salida. La validación de los 4.096 píxeles y la creación de los programas quedaron fuera del reloj.

| Lista | Mediana inicial | Barreras al acceder | Barreras agrupadas | Grabación final |
| --- | ---: | ---: | ---: | ---: |
| DIRECT | 13,320 ms | 13,087 ms | 12,780 ms | 0,096 ms |
| COMPUTE | 13,198 ms | 13,082 ms | 13,074 ms | 0,100 ms |

Las diferencias de tiempo total son pequeñas respecto de la variación entre corridas. El programa de medición habitual alterna 12 muestras de cada tipo de lista con la compilación actual. Queda medir en la Legion.

El alcance de escritura se limita a Texture2D RGBA8 UNORM de un nivel por recurso, con hasta ocho vistas UAV según el adaptador. Las consultas de formato separan muestreo, destino de dibujo y escritura. La lectura tipada por UAV, los kernels DXIL y los volúmenes de Direct3D 12 siguen pendientes. La [prueba de lectura](#lectura-de-texturas-desde-el-juego) verifica el envío de programas de cómputo al receptor externo. Los tres juegos necesitan pruebas completas con Steam en la Legion.

## Borrados UAV de Direct3D 12

```sh
tools/mac-probes compute12-clear compute12-partial compute12-mismatch compute12-invalid
tools/check-shaders
tools/check-sampling12 --clears 512
```

`ClearUnorderedAccessViewFloat` admite texturas 2D RGBA8 UNORM de un nivel. El borrado completo usa `vkCmdClearColorImage`. Para regiones parciales, Black genera una sola vez un shader de cómputo con grupos de 8 × 8. Los límites derechos e inferiores son exclusivos. Se recortan las coordenadas al tamaño de la imagen, se omiten las regiones vacías y se rechazan las invertidas. Hay un límite de 4.096 rectángulos por llamada.

El descriptor de CPU se lee al grabar. El descriptor de GPU, la generación del recurso y su estado se comprueban al ejecutar. Una barrera UAV global cubre las escrituras de cómputo y transferencia. Un borrado posterior puede sustituir al anterior cuando ambos usan la misma vista y la misma región o cuando el último cubre toda la textura. Solo se admite entre ambos una barrera UAV sobre el mismo recurso. Se conservan las barreras globales y los accesos intermedios.

Los dos programas de prueba positivos comprobaron cada píxel de dos imágenes de 64 × 64. El programa del invitado sobrescribió el cuadrante superior izquierdo tras el borrado. Se probaron rectángulos superpuestos, vacíos y recortados. Ambos programas devolvieron `0xc0002000` en ocho ejecuciones con `--compare-stores`. Las dos pruebas negativas detectaron un descriptor de GPU sustituido después de grabar y un rectángulo invertido.

### Coste de 512 borrados y lectura de la imagen

En el M3 Pro se alternaron 24 mediciones por caso y versión en orden pseudoaleatorio tras un calentamiento. Se midieron la grabación, el envío, la copia, la espera y el mapeo. La preparación del shader y la comprobación de los 4.096 píxeles quedaron fuera del reloj. Las cifras son medianas de la tanda completa en milisegundos.

| Región | Todas las escrituras | Omitiendo las reemplazadas | Grabación final |
| --- | ---: | ---: | ---: |
| Imagen completa de 64 × 64 | 21,310 | 0,598 | 0,099 |
| Mismo rectángulo de 59 × 56 | 13,824 | 0,574 | 0,135 |
| Dos rectángulos distintos en alternancia | 13,660 | 13,588 | 0,157 |

Solo los dos primeros casos permiten eliminar escrituras redundantes consecutivas. La tercera fila conserva las 512 operaciones. El comando de medición habitual toma 12 muestras por caso con la compilación actual. Los tiempos corresponden a una prueba sintética fuera de pantalla. Quedan pendientes la medición en Android y los tiempos por cuadro durante el juego.

## Presentación de Direct3D 12 entre procesos

```sh
tools/mac-lab --pad
tools/check-display12 --samples 9
tools/check-embedded-shaders --lab12 .local/ghost.exe .local/UnityPlayer.dll
tools/mac-build --lab-test
tools/mac-build --lab-lint
```

`tools/mac-lab` abre dos procesos ARM64. El primero ejecuta el PE de Windows. El segundo usa el receptor de DroidDeck Black con una superficie Vulkan fuera de pantalla. Ambos intercambian claves efímeras en un directorio privado de la Mac y utilizan el mismo transporte local autenticado de la variante de laboratorio de Android. La opción `--pad` simula el botón A y movimiento horizontal del mando en el receptor. Para ver los bytes RGBA de cada presentación de Direct3D 11 o 12 se puede indicar un directorio vacío en `BLACK_LAB_CAPTURE`. Las capturas requieren leer la GPU y se desactivan durante las mediciones de tiempo.

El receptor compila los programas de vértices y píxeles y determina la cantidad y el tipo de descriptores a partir de los shaders. El invitado conserva una copia compacta de los texeles escritos por CPU. Un dibujo, un borrado o una escritura de cómputo local invalida esa copia. Si no hay una versión válida se rechaza la lectura en otro proceso. La caché del receptor distingue la generación del recurso, el formato de la vista y las actualizaciones. Cuando se llena, libera primero las entradas menos recientes que ningún dibujo del lote esté usando. Cada registro cifrado admite hasta 65.519 bytes de datos. Los programas y lotes grandes se reconstruyen en una zona reutilizable y los trozos de textura se copian directamente a memoria de subida Vulkan.

### Comprobaciones en el M3 Pro

- `textured12` alternó dos texturas de 130 × 128, cambió las constantes y actualizó una textura en el quinto cuadro. La prueba verificó los 532.480 píxeles de ocho cuadros a 260 × 256 con y sin mando simulado. Los códigos x64 fueron `0xd1370008` y `0xd1300008`, respectivamente.
- `textured12-grid` alternó dos vistas en 832 dibujos por cuadro con recortes de 10 × 8. La geometría empieza en el byte 66.048 de una reserva de 8 MiB. Tanto la subida de vértices como las órdenes de cada cuadro ocuparon varios mensajes. Coincidieron los 532.480 píxeles. En cada sesión se enviaron tres cargas de imagen que suman 199.680 bytes sin contar cabeceras. Las filas en memoria invitada tienen 768 bytes de paso, de los que solo 520 corresponden a texeles.
- `--lab12` ejecutó cinco combinaciones de shaders extraídos de la copia local de Ghost of Tsushima y seis de UnityPlayer. Se comprobaron 45.056 píxeles de las capturas del receptor sobre entradas de prueba. Para las correcciones de gamma se admitió una unidad de diferencia en RGB. Los demás canales se compararon exactamente. El par de Unity con un arreglo de texturas sigue pendiente en Direct3D 12.
- Los programas con dos búferes RGBA8 y tres BGRA8 a 1920 × 1080 devolvieron `0xd1270708` con entrada simulada. La prueba de Direct3D 11 devolvió `0x70708`. Las tres ejecuciones completaron 1.800 presentaciones cada una.

Se intercalaron nueve ejecuciones por programa tras una tanda de calentamiento. Cada ejecución presentó 1.800 cuadros con entrada simulada. La media por ejecución usa el intervalo entre la primera y la última respuesta de presentación. Excluye el arranque, la carga inicial y las capturas.

| Programa | Resolución | Mediana de las medias | Mínimo | Máximo |
| --- | --- | ---: | ---: | ---: |
| Triángulo `present12` | 960 × 540 | 0,3908 ms | 0,3764 ms | 0,4005 ms |
| `textured12-live` | 260 × 256 | 0,3913 ms | 0,3800 ms | 0,3990 ms |

El programa con texturas transfirió las mismas tres imágenes durante cada tanda larga. Los tiempos describen cargas sintéticas distintas, sin compositor Android ni sincronización con el panel. Faltan las mediciones en la Legion, el mando físico y la presentación de cuadros producidos por los tres juegos.

## Superficies intermedias entre procesos

```sh
tools/check-display12 --samples 9
tools/check-embedded-shaders --lab-passes12 --no-build .local/ghost.exe .local/UnityPlayer.dll
tools/check-embedded-shaders --lab-filter12 --no-build .local/ghost.exe .local/UnityPlayer.dll
```

El juego puede dibujar en una textura, aplicar un filtro de cómputo y usar el resultado al componer el cuadro. El receptor recibe cada programa de cómputo DXBC una vez y Black lo traduce a SPIR-V. Solo se envían los identificadores de las superficies intermedias y las órdenes necesarias para usarlas. La GPU conserva los texeles entre listas de comandos y entre cuadros. La captura de prueba lee el cuadro final en el propio receptor.

Cada envío auxiliar tiene su propia señal de finalización. Solo `Present` avanza el contador de cuadros y devuelve la entrada XInput. La caché protege las imágenes que tienen su única copia en la GPU hasta que el invitado las libera o sustituye su contenido. Las superficies con acceso de dibujo o cómputo creadas con el receptor conectado pueden prescindir de la reserva de imagen nativa del emisor. En las cargas de CPU se guarda una copia compacta en el emisor y solo se crea la imagen de Vulkan en el receptor.

Se comprobó la salida en la Mac con Apple M3 Pro el 13 de diciembre de 2026.

- `passes12-lab` dibujó en una superficie BGRA8 sin tipo mediante una vista UNORM y después la leyó como textura. `filter12-lab` añadió un filtro que escribe una imagen RGBA8 con los canales rojo y azul intercambiados.
- `filter12-split` separó el dibujo, el cómputo y la composición en tres envíos. `filter12-regions` combinó borrados completos y parciales, barreras globales y escrituras de cómputo que preservan 16 columnas entre cuadros. Las dos pruebas recibieron entrada simulada.
- Los cuatro programas coincidieron con las referencias en 131.072 píxeles en total, ocho cuadros de 64 × 64 por programa, con tolerancia de una unidad en RGB y coincidencia exacta de alfa. Cada programa recibió dos cargas de texeles que suman 32 bytes. Las ocho ejecuciones locales de cada uno con `--compare-stores` coincidieron.
- En cada modo de shaders extraídos se ejecutaron cinco pares de Ghost of Tsushima y seis de UnityPlayer. La pasada inicial utiliza esos shaders con datos artificiales. El filtro y la composición son del programa de prueba. Se verificaron 90.112 píxeles entre ambos modos. El par de Unity que usa un arreglo de texturas sigue pendiente.

Se alternaron nueve ejecuciones de 1.800 cuadros por programa tras una tanda de calentamiento, con XInput simulado y sin capturas. Cada muestra mide el tiempo medio entre respuestas de presentación a partir del primer cuadro.

| Programa | Resolución | Mediana de las medias | Mínimo | Máximo |
| --- | --- | ---: | ---: | ---: |
| `present12` | 960 × 540 | 0,3836 ms | 0,3795 ms | 0,3949 ms |
| `textured12-live` | 260 × 256 | 0,3840 ms | 0,3740 ms | 0,3946 ms |
| `filter12-live` | 64 × 64 | 0,5702 ms | 0,5643 ms | 0,5889 ms |

El filtro devolvió `0xd1470708` con el botón A y el eje del mando simulado. Las dos cargas de imagen sumaron 32 bytes de texeles en cada ejecución de 1.800 cuadros. Esta cifra excluye geometría, shaders, comandos, cifrado y respuestas. En esta prueba las cargas iniciales de CPU se graban en una lista previa. El retorno de imágenes al proceso del juego se comprueba en la prueba de lectura.

Los tiempos corresponden a programas sintéticos fuera de pantalla. Las copias locales de Castlevania y Hades II llegaron a la solicitud de abrir Steam. Ghost of Tsushima llegó a `SteamAPI_RestartAppIfNecessary`. La presentación real y el mando de los tres juegos siguen pendientes en la Legion.

## Lectura de texturas desde el juego

```sh
tools/check-display12 --samples 9
tools/check-embedded-compute --lab12 --no-build --batch 64 --levels 4 .local/UnityPlayer.dll
tools/check-embedded-compute --d3d12 --batch 64 --levels 4 .local/UnityPlayer.dll
```

`CopyTextureRegion` puede llevar al proceso del juego una imagen intermedia o el búfer de presentación RGBA8. El receptor copia los texeles en el punto solicitado de la lista y conserva el resultado aunque haya más escrituras en la misma imagen. Cuando termina el trabajo de la GPU, devuelve hasta 128 MiB por lista en mensajes autenticados. Las imágenes de una misma lista comparten el búfer de transferencia y se devuelven en orden.

El productor valida el recurso de destino, el desplazamiento y el tamaño de la copia. Al recibir los texeles reconstruye el paso de fila del búfer READBACK. Un mensaje parcial puede quedar pendiente entre dos consultas de `GetCompletedValue`. La señal llega al invitado cuando dispone de todas las filas. Si la copia de CPU sigue vigente y no hay lecturas anteriores pendientes en la misma lista, Black puede atender la solicitud en el proceso del juego.

Las pruebas en dos procesos del M3 Pro usaron imágenes de 259 × 68 con 1.036 bytes activos por fila, un paso de 1.280 bytes y un desplazamiento inicial de 512 bytes. Cada programa positivo comprobó 105.672 píxeles desde el PE x64, incluidas las zonas que debían conservar escrituras anteriores.

| Programa | Caso comprobado | Imágenes recibidas | Bytes de texeles recibidos |
| --- | --- | ---: | ---: |
| `readback12` | Copias RGBA y BGRA, presentación antes de esperar | 4 | 281.792 |
| `readback12-back` | Incluye el búfer de presentación y sondeo de la señal | 5 | 352.240 |
| `readback12-cpu` | Primera lectura resuelta con los datos de CPU | 3 | 211.344 |

Los tres programas devolvieron `0xd1500001`. Se rechazó la escritura en un búfer READBACK que seguía mapeado. Las pruebas de dibujo, filtros y mando de `tools/check-display12` exigen que el invitado no reciba imágenes si no pide leerlas.

El shader 2D extraído de la copia local de UnityPlayer se ejecutó con datos de prueba de cuatro combinaciones de dimensiones pares e impares. Se ensayaron `--levels` de 1 a 4 y `--batch` de 1, 64 y 256. En las doce combinaciones, el PE comprobó 2.720 texeles distribuidos en 16 imágenes, incluidos ceros en los niveles sin usar. El transporte registró 33.540 bytes de texeles de entrada y 10.880 de salida por ejecución. Con un despacho por combinación de dimensiones se probaron la carga de entrada, el cómputo y las lecturas en una misma lista.

Con cuatro niveles y 64 despachos por combinación de dimensiones se alternaron las dos rutas en nueve rondas tras una de calentamiento. El contador del programa x64 suma el tiempo desde la grabación de los despachos hasta `Map`, incluida la sincronización, en las cuatro combinaciones. Quedan fuera el arranque, el calentamiento, la comparación de los resultados y la presentación.

| 256 despachos y 16 lecturas | Mediana | Mínimo | Máximo |
| --- | ---: | ---: | ---: |
| Un proceso | 7,100 ms | 6,780 ms | 8,558 ms |
| Dos procesos | 7,909 ms | 7,185 ms | 11,145 ms |

En la repetición de nueve tandas de 1.800 cuadros sin solicitar lecturas, las medianas de los tiempos medios por cuadro fueron 0,3943 ms en `present12`, 0,3885 ms en `textured12-live` y 0,5876 ms en `filter12-live`. Las tres pruebas conservaron el resultado de XInput simulado y devolvieron cero bytes de imágenes al invitado. Son mediciones sintéticas en la Mac, pendientes de repetir en la Legion.

## Direct3D 11 entre procesos

```sh
tools/check-display11 --samples 12
tools/check-embedded-shaders --lab11 --no-build .local/ghost.exe .local/UnityPlayer.dll
tools/check-embedded-shaders --lab-switch11 --no-build .local/ghost.exe .local/UnityPlayer.dll
tools/mac-lab --readback-only --no-build --expect 0x53544731 target/stage11.exe
```

La primera orden compila el traductor, el receptor y los programas x64 sintéticos. Solo las dos órdenes de shaders extraídos requieren archivos de los juegos. El productor consulta las capacidades del adaptador Vulkan. El receptor crea el dispositivo lógico y conserva los recursos de la GPU entre cuadros. La sesión agrupa las órdenes pequeñas y divide las transferencias que exceden un mensaje de 65.519 bytes. Las lecturas de texturas intermedias vuelven al código x64 al solicitar los datos, incluida la consulta sin espera. Las capturas de referencia se guardan en el receptor por separado.

Resultados del 13 de diciembre de 2026 en el M3 Pro con MoltenVK, sin usar la Legion.

- Los 22 programas de lectura devolvieron sus valores esperados tras 321 lecturas y 1.549.508 bytes. Se rechazaron cuatro entradas inválidas. La prueba `stage11` escribió una textura RGBA8 de 64 × 64, copió regiones y comprobó siete niveles de resolución. Las diez lecturas sumaron 55.636 bytes.
- `tools/check-display-geometry11 --readback` comprobó ocho cuadros de 256 × 64 en cada una de tres rutas. Se verificaron 131.072 píxeles por ruta. El programa utilizó dos flujos de vértices, índices de 16 y 32 bits, un búfer de instancias de 65.568 bytes y actualizaciones parciales. El receptor devolvió cero bytes de imagen al programa cuando solo presentó. Con lectura explícita devolvió 524.288 bytes.
- Cada una de las dos pruebas de shaders ejecutó cinco pares de Ghost of Tsushima y siete de UnityPlayer con datos sintéticos. Entre ambas se comprobaron 98.304 píxeles. Se admitió una unidad de diferencia en RGB en la corrección gamma. La segunda alternó programas y constantes en el mismo cuadro. El caso con arreglo de texturas está cubierto en Direct3D 11 y sigue pendiente en Direct3D 12.
- Las 102 pruebas generales de PE y las 199 pruebas automáticas del receptor y el traductor pasaron. También pasaron por separado las dos pruebas opcionales. Las copias locales de los juegos alcanzaron la solicitud de Steam durante el arranque. Ninguna llegó a presentar un cuadro del juego en la Mac.

### Coste de presentación de Direct3D 11

La prueba empleó el mismo `present11.exe` de 1.800 cuadros con XInput simulado y las capturas desactivadas. El proceso de prueba alternó el orden de las dos versiones durante doce tandas por versión, después de un calentamiento. Para repetir la comparación, pasar a `tools/check-display11 --samples 12 --baseline` la ruta a una copia de la revisión de referencia con `tools/mac-build --lab` ya ejecutado.

| Versión | Mediana de cuadros/s | Tiempo por cuadro |
| --- | ---: | ---: |
| Receptor anterior, `8a9b39c` | 2.579,53 | 0,3877 ms |
| Receptor con recursos y lecturas | 2.601,60 | 0,3844 ms |

La mediana desde el inicio de la autorización local hasta la confirmación del primer cuadro fue de 27,724 ms en la versión nueva. La referencia carecía de esa medición. El tiempo por cuadro se calculó a partir de la tasa después del primer cuadro. El cambio entre medianas fue inferior al 1 %. Los valores miden el programa sintético fuera de pantalla y excluyen el compositor y el panel de Android.

## Cómputo de Direct3D 11 entre procesos

El proceso x64 traducido envía el shader de cómputo una vez al crearlo. El receptor de Black ejecuta las órdenes y conserva las texturas RGBA8 en la GPU. Hasta 256 llamadas consecutivas a `Dispatch` con el mismo programa, dimensiones y recursos comparten un registro de transporte. Vulkan ejecuta todas las llamadas y mantiene las dependencias de memoria entre ellas. Una operación distinta cierra el grupo. La opción `--single-dispatch` desactiva la agrupación.

```sh
tools/mac-probes volume11 volume11-short
tools/check-display11 --samples 9
tools/check-embedded-compute --lab11 --no-build --batch 64 --levels 4 --compare-dispatches 16 .local/UnityPlayer.dll
tools/check-embedded-compute --lab-present11 --no-build --batch 64 --levels 4 .local/UnityPlayer.dll
```

Las dos últimas pruebas leen dos shaders DXBC de una copia local de UnityPlayer y emplean entradas sintéticas. La prueba de presentación usa solo el shader 2D. El 13 de diciembre de 2026 se obtuvieron los siguientes resultados en un M3 Pro con MoltenVK.

- Al generar cuatro niveles se comprobaron 2.720 texeles en cuatro combinaciones de dimensiones pares e impares en 2D y 37.440 en ocho combinaciones en 3D. La tolerancia fue de una unidad por canal escrito. Los niveles sin escribir debían permanecer en cero.
- El dibujo muestreó los cuatro niveles de la textura 2D en cuadrantes de 32 × 16. El receptor verificó mediante capturas los 8.192 píxeles de cuatro cuadros. El programa x64 presentó sin leer imágenes de vuelta.
- `volume11` comprobó 234.132 bytes en 15 lecturas, con cinco niveles de una textura de 33 × 21 × 25, separación entre filas y entre planos, copias y actualizaciones. Se rechazó un plano un byte más corto de lo requerido.
- La batería de lectura del receptor alcanzó 24 programas, 340 lecturas y 1.862.488 bytes. Se rechazaron cinco entradas inválidas. Las 104 pruebas generales de PE y las 209 del traductor con el receptor pasaron. Se ejecutaron aparte las dos pruebas opcionales y ambas pasaron.

La tabla muestra la mediana de 16 ejecuciones por modo después de un calentamiento, alternando su orden. El reloj del programa x64 cubre las llamadas a `Dispatch`, la sincronización, las copias y el retorno de datos hasta `Map`. Se excluyen el arranque, la compilación de shaders y la lectura de calentamiento. Los registros de la tabla corresponden solo a las llamadas medidas.

| Textura | Llamadas | Registros individuales | Registros agrupados | Tiempo individual | Tiempo agrupado |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2D | 256 | 256 | 4 | 9,602 ms | 9,021 ms |
| 3D | 512 | 512 | 8 | 19,739 ms | 19,805 ms |

La reducción del tráfico de órdenes fue reproducible. La mediana bajó un 6 % en 2D y subió un 0,3 % en 3D en esta tanda. Hay variación entre ejecuciones. En la prueba separada de presentación de 1.800 cuadros con mando simulado, la mediana de nueve muestras fue de 27,596 ms hasta el primer cuadro y 0,3875 ms por cuadro posterior fuera de pantalla. Estas cifras describen los programas de prueba en la Mac. Falta medir los juegos en la Legion.

## Consultas de GPU en Direct3D 11

Black admite `EVENT`, `TIMESTAMP` y `TIMESTAMP_DISJOINT` en el receptor cuando el adaptador ofrece las capacidades correspondientes. El código x64 puede comprobar si la GPU terminó el trabajo y calcular tiempos con el reloj de Vulkan. Un `GetData` sobre una consulta sin terminar devuelve `S_FALSE`. Con `D3D11_ASYNC_GETDATA_DONOTFLUSH` la comprobación no fuerza el envío del trabajo pendiente a la GPU.

La confirmación de cada cuadro puede incluir hasta 64 resultados junto con el estado del mando. Los demás se leen por separado cuando se piden. Una nueva marca invalida el resultado anterior de esa consulta. En cuadros sin consultas se conserva la respuesta de 24 bytes.

```sh
tools/check-display11 --query-samples 11 --samples 11
tools/mac-lab --no-build --queries-only --expect 0x51313154 target/query11.exe
tools/mac-lab --no-build --pad --expect 0x70708 target/presentquery11.exe
tools/mac-lab --no-build --single-query --pad --expect 0x70708 target/presentquery11.exe
```

- `query11` comprobó el envío explícito con `Flush`, la consulta sin envío, la liberación de objetos con marcas pendientes, la reutilización del reloj y la creación de un segundo dispositivo en la misma conexión.
- `queryburst11` repitió las marcas de 66 eventos por cuadro y liberó uno antes de presentar. Con tres consultas de tiempo y otro evento se obtuvieron 69 resultados por cuadro. En cuatro cuadros se recibieron 256 resultados junto con el estado del mando y 20 por separado. Las capturas de 960 × 540 coincidieron byte a byte con las cuatro de `presentshort11` sin consultas, tanto al agrupar como al pedir los 276 resultados individualmente.
- `presentquery11` leyó cuatro resultados por cuadro y repitió la lectura de la marca final. En 1.800 cuadros se comprobaron 7.200 resultados y 1.800 lecturas repetidas. Agruparlos eliminó las 7.200 solicitudes independientes al receptor. El programa x64 no solicitó píxeles de vuelta.

### Coste de las consultas

Medianas del 13 de diciembre de 2026 en un M3 Pro con MoltenVK fuera de pantalla y XInput simulado. Cada comparación alternó el orden durante 11 ejecuciones por modo tras el calentamiento, con las capturas desactivadas. El primer tiempo incluye la autorización del canal. El siguiente se calcula desde la primera presentación confirmada hasta la última. Para comparar la ruta sin consultas, añadir `--baseline` con la ruta de una copia de `895152a` compilada con `tools/mac-build --lab`.

| Programa y modo | Primer cuadro | Tiempo por cuadro posterior |
| --- | ---: | ---: |
| `presentquery11`, consultas separadas | 28,580 ms | 0,7969 ms |
| `presentquery11`, resultados junto con el mando | 28,802 ms | 0,4625 ms |
| `present11` sin consultas en `895152a` | 27,899 ms | 0,3904 ms |
| `present11` sin consultas en la versión nueva | 38,038 ms | 0,3945 ms |

En el caso con cuatro resultados por cuadro, agrupar redujo un 42 % el tiempo por cuadro posterior al primero. La comparación sin consultas dio una diferencia de 0,0041 ms por cuadro y un aumento de 10,139 ms hasta el primer cuadro.

En una segunda comparación sin consultas, tras otra ejecución de calentamiento y 20 tandas por versión, las medianas fueron de 28,251 ms hasta el primer cuadro y 0,3901 ms por cuadro posterior en la referencia, frente a 27,753 ms y 0,3905 ms en la versión nueva. El retraso inicial de la primera tanda no se reprodujo. Estas medidas incluyen la comunicación entre los dos procesos en la Mac. Sigue pendiente verificar los tiempos y los controles con los juegos en Android.

Pasaron los 107 programas de prueba x64, las 211 pruebas del traductor y el receptor, y las dos pruebas opcionales con archivos locales. Los tres ejecutables comerciales llegaron a la solicitud de Steam en la Mac. La ejecución de los juegos con la sesión de Steam de la Legion queda para la siguiente prueba en el dispositivo.

## Proyecto de Unity para Windows

El 13 de diciembre de 2026 se compiló una escena propia en Unity 6000.3.30f1, con el reproductor Windows x64 Mono y Direct3D 11. El editor de Mac necesita el módulo Windows Build Support de Mono. El script prepara el proyecto bajo `target/unity-probe`. No distribuye el editor ni el reproductor.

```sh
tools/build-unity-probe "$UNITY_EDITOR"
tools/mac-lab --unity-probe
tools/mac-lab --no-build --unity-probe --pad
```

La cámara empieza en rojo. El código de actualización elige azul mientras no haya visto el primer botón del mando y verde tras la pulsación. Solicita la salida tras 120 actualizaciones con código 41 o 42. El ensayo todavía termina con error antes de presentar un cuadro. En la primera ejecución faltaba la enumeración de módulos. Al incorporar el TEB compartido, las tablas de funciones, los archivos temporales, las conversiones de hora, las rotaciones con acarreo y la mezcla de colores, el motor creó texturas y búferes y llegó al arranque de audio. FMOD informó de un error de dispositivo antes de un acceso inválido. Este proyecto permite reproducir problemas de Windows y Unity sin Steam. Castlevania usa otra versión de Unity con IL2CPP.

## Estado gráfico y píxeles

Los programas x64 `blend11` y `blend12` verifican 4.096 y 36.864 píxeles respectivamente. La prueba de Direct3D 11 incluye factores constantes dinámicos, máscaras de escritura y restauración del estado. La de Direct3D 12 comprueba la mezcla con una y dos instancias y el canal alfa del destino. El traductor genera variantes Vulkan para los factores y las operaciones estáticas. En Direct3D 11 un cambio exclusivo de constantes se emite en el búfer de órdenes sin recompilar la variante. En Direct3D 12 solo se aceptan factores estáticos.

El validador de estado fijo de Direct3D 12 se comparte con `tools/check-pipeline12`. Cinco rechazos capturados durante el arranque de Ghost correspondían a una sola combinación de mezcla alfa. El registro se reprodujo en la Mac antes y después del cambio. La prueba de píxeles usa shaders propios y se ejecuta aparte.

En nueve pasadas intercaladas de 1.800 cuadros de `present11`, la mediana en la Mac M3 Pro fue de 0,3906 ms por cuadro, frente a 0,3897 ms en `db5665c`. Los tiempos hasta el primer cuadro fueron de 28,566 y 29,275 ms respectivamente. Con `tools/check-display12 --no-build --samples 5`, las medianas de tiempo medio por cuadro fueron 0,3867 ms en `present12`, 0,3900 ms en `textured12-live` y 0,5819 ms en `filter12-live`. Son pruebas sintéticas fuera de pantalla. Pasaron 111 programas x64 locales y 26 ensayos de lectura en dos procesos para Direct3D 11, con 356 lecturas y 2.113.004 bytes.

## Espera de cuadros y precisión de los shaders

El PE x64 `wait11` usa una ventana de 1920 × 1080 y dos búferes con los parámetros de DXGI que solicitó Unity en la Legion. Comprueba los descriptores de la cadena, la textura y la vista, la vida del recurso al conservar la vista y los límites de latencia de `IDXGISwapChain2`. Presenta ocho cuadros y exige que la espera de cada uno consuma una señal. La señal se repone al terminar la presentación de Black. El modo fuera de pantalla completa el trabajo de Vulkan antes de devolver el control. El indicador de entrada de shader queda reflejado en el descriptor del búfer. Muestrear ese búfer desde un shader sigue pendiente.

El ensayo `blend12` habilita la mezcla independiente con un único destino de color, como en la primera configuración registrada por Hades II. Se mantienen las comprobaciones de píxeles y el rechazo de destinos múltiples. El caso `precise_color` de `tools/check-shaders` usa DXIL de un programa propio compilado con DXC. El lector acepta los metadatos de instrucciones `dx.precise`, valida el nodo y marca la aritmética sin permisos de optimización rápida con `NoContraction` en SPIR-V. La prueba comprueba las decoraciones y ejecuta `spirv-val`. Otros tipos de metadatos de instrucción siguen dando error.

Con el receptor recompilado y el control de latencia implementado, `wait11` presentó ocho cuadros también al separar el proceso de Vulkan del traductor. En nueve pasadas intercaladas de 1.800 cuadros de `present11`, el tiempo mediano fue de 0,4101 ms por cuadro frente a 0,4073 ms en `db5665c`. Hasta el primer cuadro se midieron 29,395 y 28,924 ms respectivamente. Estas cifras no permiten afirmar una ganancia de velocidad. Pasaron las 112 pruebas de ejecutables x64 de la Mac.

## Casos reproducibles de arranque en Windows x64

`tools/mac-probes iocp cbv66 sampleback11` reconstruye únicamente los tres programas de esta tanda. Para comprobar los mismos binarios en la Legion tras reservar el dispositivo, ejecutar `tools/android-probes "$SERIAL" --reuse-pe iocp cbv66 sampleback11`.

- `iocp` verifica el orden de los paquetes, una notificación desde otro hilo, la lectura y escritura con `OVERLAPPED` sobre un archivo temporal y la retirada por lotes. La espera cede el turno al planificador cooperativo. El acceso al almacenamiento del anfitrión sigue siendo síncrono. No hay ejecución de APC.
- `cbv66` comprueba 4.096 píxeles con el shader propio `solid` de Shader Model 6.6. Cada mitad de la imagen usa una constante de color distinta. El programa calcula `mad(tint, 0.5, 0.25)` con la operación 46 de DXIL y contrasta los colores resultantes. `tools/check-shaders` valida por separado los accesos desde las etapas de vértices y píxeles con `shifted` y `tinted`.
- `sampleback11` crea vistas lineal y sRGB sobre el búfer RGBA8 de la ventana, lee el color en un shader de cómputo y verifica 256 píxeles después de cambiarlo. La textura auxiliar se reserva al primer despacho que necesita leer el búfer. Vulkan copia la imagen dentro de la GPU y cada vista reutiliza esa copia hasta que se vuelve a escribir, se enlaza como destino o se presenta el cuadro. Con el receptor separado se verificaron ocho despachos, cuatro registros y cuatro lecturas del resultado de 8 × 8, 1.024 bytes en total. El destino sRGB para escritura sigue pendiente.

La medición estática `arm::coverage::measure` cuenta las instrucciones de rangos de función que se pudieron decodificar completos. Omite `NOP` e `INT3` y separa las operaciones de cadena que atiende el despachador. No mide frecuencia de uso, corrección de la traducción ni compatibilidad con servicios de Windows o la GPU.

| Archivo local | Instrucciones emitidas directamente | Instrucciones analizadas | Rangos descartados por decodificación |
| --- | ---: | ---: | ---: |
| Ghost | 3.623.759 | 3.655.112 | 797 |
| Hades II | 836.048 | 836.142 | 130 |
| Castlevania, UnityPlayer | 5.772.262 | 5.773.101 | 394 |
| Castlevania, GameAssembly | 11.565.356 | 11.565.779 | 1.104 |

El ejecutable de arranque de Castlevania solo aportó 147 instrucciones a este análisis y 306 rangos no se pudieron decodificar. Las dos bibliotecas se miden por separado.

En otra tanda intercalada de nueve pasadas de 1.800 cuadros sintéticos de `present11`, con la lectura del búfer disponible y antes de los cambios en `FMad` y los alias de hilos, se midieron 0,3974 ms por cuadro frente a 0,3909 ms en `db5665c`. El primer cuadro tardó 29,466 ms frente a 29,442 ms. Se comprobaron 7.200 consultas y 1.800 lecturas repetidas en ambos modos. La diferencia de +1,66 % en el tiempo por cuadro merece seguimiento. La medición no estima los FPS de los juegos.

### Diagnóstico de shaders y coordenadas de píxel

Cuando falla la traducción del shader de vértices de Direct3D 12 con `BLACK_LOG` activo, se analiza también el de píxeles. Un PE propio con una etapa de vértices incorrecta y la función `trig` registró los dos rechazos en la misma solicitud. La ruta de éxito sigue compilando una sola vez cada etapa. En errores de memoria, el historial de `BLACK_LOG=recent` distingue los hilos y la dirección relativa al módulo. La búsqueda de función en las tablas de Windows solo se ejecuta tras el fallo.

`project` y `screen` reprodujeron respectivamente los errores de constante entera y entrada de sistema. Los 38 módulos de `tools/check-shaders` pasaron la validación de Vulkan y los 117 PE de la Mac pasaron sus comprobaciones, incluido `screen66`. La batería de laboratorio pasó 264 pruebas y omitió dos optativas.

Se comparó con `382ef93` sobre Apple Silicon, alternando el orden de los dos binarios de `tools/check-shaders` durante nueve rondas sin compilaciones simultáneas. Cada cifra es la mediana de nueve resultados de `BLACK_BENCHMARK_SHADERS=1`, cada uno con once muestras de 2.000 pares de shaders. La unidad es nanosegundos por traducción y enlace de un par de vértices y píxeles. Las diferencias quedan dentro de la dispersión de las muestras.

| Entrada | Referencia | Actual |
| --- | ---: | ---: |
| DXBC | 1.462 | 1.461 |
| DXBC aritmética | 2.583 | 2.587 |
| DXBC máscaras | 2.203 | 2.203 |
| DXIL | 16.739 | 16.762 |

Con la comparación de flotantes, el descarte de fragmentos y la última fila parcial del búfer de constantes, pasaron los 40 módulos y los 118 PE. La misma prueba intercalada frente a `7257c81` dio 16.681 ns frente a 16.835 ns para DXIL, 1.442 frente a 1.459 para DXBC, 2.580 frente a 2.583 para aritmética y 2.190 frente a 2.175 para máscaras. Esta variación no demuestra una mejora de rendimiento. `tools/mac-probes cutout66 screen66 cbv66` permite comprobar por separado el recorte, las coordenadas y los colores constantes.

### Espacios de registros y muestreo DXIL

`tools/mac-probes sample66` crea dos destinos de dibujo contiguos dentro de una textura. El vértice usa un desplazamiento de `b0, space0` y la última fila de un búfer de 128 bytes de `b0, space1`. Ambos valores cambian entre mitades. Los píxeles leen `t0` y `s0` del espacio 1. Se verificaron 4.096 píxeles y el resultado `0xe0001000` en Vulkan local. El PE no abre una ventana ni el receptor separado. El mismo HLSL compilado para 6.0 y 6.6 produjo SPIR-V idéntico tras el enlace. Se validaron 44 módulos, 119 PE, 222 pruebas unitarias de Mac y 267 de laboratorio, con dos optativas omitidas en cada batería unitaria.

La firma raíz resuelve los espacios al crear el pipeline. Las llamadas de dibujo conservan la disposición de descriptores de Vulkan y la caché de tablas. En las nueve rondas intercaladas frente a `e3c1e65`, la mediana de traducción y enlace del par DXIL de referencia pasó de 16.562 a 16.525 ns. Las tres variantes DXBC variaron entre −0,99 % y +1,32 %. El par de referencia no incluye el nuevo muestreo.

### Texturas de color y condiciones

En la GPU local, `tools/mac-probes --reuse-pe attachment11 attachment11-swap select66` valida las vistas lineal y sRGB sobre el mismo almacenamiento, la vista sRGB de la cadena de presentación y la selección de valores booleanos y flotantes en shaders DXIL. Se comparan 32.768, 4.096 y 36.864 píxeles respectivamente. La ruta nueva de destinos de color se ejecuta en el proceso local. El protocolo del visor remoto aún no transporta esas operaciones.

La batería completa pasó 122 de 122 PE en la Mac. Las pruebas unitarias pasaron 222 casos locales y 267 del laboratorio, con dos omitidos en cada configuración. `tools/check-shaders` validó los 46 módulos SPIR-V.

### Profundidad y ramas de shader

`tools/mac-probes --reuse-pe depth11 cast66` reproduce dos pedidos recibidos en la Legion. El primer PE comprueba 8192 píxeles en dos lecturas tras combinar color y profundidad con stencil. El segundo comprueba 36.864 píxeles usando conversiones de tipos, ramas y valores de convergencia en DXIL. El estado de profundidad admite por ahora el valor predeterminado de D3D11 con un destino de color. Se usan texturas DXGI 19 o 20 y vistas 20 sin multimuestreo. Un recurso de contenido inicial indefinido empieza con profundidad 1 y stencil 0.

Al cambiar de vista se conserva el enlace de los shaders y se vuelve a elegir el pipeline si cambia el formato efectivo o la presencia de profundidad. Con `tools/check-display11 --no-build --samples 9 --baseline RUTA` se comprobaron también 26 programas de lectura y 7200 resultados de consultas. Para cada binario se alternaron nueve tandas de 1800 cuadros de presentación sintética en M3 Pro. La mediana de tiempo por cuadro fue 0,4177 ms con `7e19727` y 0,4137 ms con los nuevos destinos. La mediana hasta el primer cuadro pasó de 28,720 a 29,314 ms. Estas mediciones pertenecen al ensayo de presentación del laboratorio.

Con `BLACK_BENCHMARK_SHADERS=1 ./check` desde `target/shader-probe` se midió la traducción y el enlace de un par de shaders de un solo bloque. El primer ensayo con ramas dio 17.658 ns frente a 16.637 ns en `7e19727`. Tras separar el final del flujo de bits de la lectura frecuente, reutilizar el almacenamiento de abreviaturas y simplificar los enteros cortos, nueve rondas alternadas dieron 12.152 ns frente a 16.756 ns. Los tres ensayos DXBC variaron menos de 1,4 %.

#### Repetición de un error de DXIL

En un ciclo de una sola ejecución por título, `BLACK_TEST_SHADER_PAIR=1` permite conservar el primer par de contenedores de shaders cuyo traductor falle. Cuando se recupera, el ciclo imprime el comando `tools/check-embedded-shaders --pair12 .local/shader-pairs/HASH.pair`. El comando traduce ambas etapas independientemente, valida el SPIR-V generado con Vulkan 1.0 y comprueba el enlace entre ellas. Puede repetirse tras editar el traductor sin abrir Steam. Todavía hace falta probar en la Legion el estado del pipeline, los recursos, el dibujo y la entrada.

La captura es opcional y se limita a dos contenedores DXBC válidos de hasta 1 MiB cada uno. El archivo se comprueba por SHA-256 y se guarda con permisos 0600 dentro de `.local/`. Se elimina la copia de la tablet con el directorio temporal del ensayo. Los pares de juegos son privados y deben quedar fuera de Git.

Para repetir la comparación, usá `tools/compare-shaders --baseline RUTA` con una copia separada de Black. Comprueba que los archivos de entrada sean idénticos, alterna ambos procesos y comunica las medianas. Una segunda ejecución contra `7e19727` midió 12.234 ns frente a 16.897 ns en DXIL, una reducción del 27,6 %.

### Lecturas dinámicas y consulta de ventana

El primer par capturado de Hades II permitió reproducir en la Mac la clasificación de valores especiales, los límites de enteros, dos ramas con salida común y el índice dinámico de un búfer de constantes. El par de la aplicación ya se traduce y enlaza, y pasa la validación SPIR-V de Vulkan 1.0. Su contenido se conserva únicamente en el directorio privado de pruebas. La prueba independiente `indexed66` comprueba que se distingan las tres ramas y que se eviten accesos fuera del búfer incluso para índices negativos.

Pasaron los 125 PE x64, 231 pruebas del núcleo y 276 del laboratorio, con dos omitidas por configuración. Se validaron 51 módulos de shader. Tras agregar las ramas anidadas, nueve rondas de `tools/compare-shaders` contra `7e19727` dieron 12.284 ns frente a 16.486 ns por par DXIL de un bloque. Los tres casos DXBC variaron entre −0,41 % y +0,54 %.

La consulta Win32 `DwmGetWindowAttribute` para `DWMWA_EXTENDED_FRAME_BOUNDS` devuelve el rectángulo de la superficie que gestiona Black. Se comprueban coordenadas negativas, movimiento, maximización, destrucción y ventanas de mensajes. El soporte de otros atributos se limita a los valores 1, 5 y 14.

### Profundidad de Direct3D 12

Black admite una vista D32_FLOAT de una textura D32_FLOAT o R32_TYPELESS de una muestra junto con un destino de color. Las pruebas `depth12` y `depth12-read` comprueban 4096 píxeles cada una con escritura y con lectura de profundidad. Se probaron además las ocho comparaciones con dos máscaras y tres profundidades en Vulkan. Quedan pendientes las copias, el muestreo desde shaders, el dibujo sin color y el envío de la vista al visualizador remoto. El registro `pso12-v2` permite reproducir la comparación y la máscara en la Mac. Una captura v1 que habilita profundidad carece de esos dos campos y se informa como incompleta.

Pasaron 127 PE, 235 pruebas de núcleo y 280 de laboratorio, con dos omitidas en cada suite de Rust. En cinco rondas de 1800 cuadros fuera de pantalla, las medianas de tiempo medio quedaron en 0,3966 ms para `present12`, 0,4004 ms para `textured12-live` y 0,5985 ms para `filter12-live`. En nueve rondas de Direct3D 11 se midieron 0,4242 ms frente a 0,4104 ms en `7e19727`. Conviene repetir la comparación para aislar esa diferencia del 3,4 %.

### Salida de profundidad de DXIL

Las firmas de píxeles pueden incluir un color y una salida escalar `SV_Depth` en cualquier orden. El compilador comprueba los índices, las máscaras y los tipos de ambas firmas, emite `FragDepth` con `DepthReplacing` y conserva el valor escalar hasta el almacenamiento. Pasaron 52 módulos SPIR-V, 128 PE, 235 pruebas de núcleo y 280 de laboratorio, con dos omitidas en cada suite de Rust.

`tools/check-embedded-shaders --pair12` sin rutas valida todos los pares locales y permite identificar varios fallos de traducción en la misma pasada. Con dos pares, la mediana de compilar el verificador y validarlos bajó de 1,055 s a 0,395 s en tres rondas por versión al evitar la optimización del ejecutable de diagnóstico. Se conserva la comprobación de desbordamientos. El traductor del juego mantiene su perfil optimizado.

Los dos pares de Hades II se enlazaron y validaron. En nueve rondas de la prueba sintética rápida, la traducción y enlace DXIL midió 12.090 ns frente a 16.316 ns de `7e19727`. En 13 rondas adicionales de presentación de Direct3D 11 se midieron 0,4258 ms frente a 0,4207 ms por cuadro fuera de pantalla, una diferencia de 1,2 %.

### Verificación aislada para trabajo en paralelo

Prepará los archivos que se van a probar con `git add` y ejecutá `tools/check-staged` desde Black. El verificador imprime el identificador del árbol del índice y extrae solo ese contenido en un directorio temporal privado. Reconstruye los PE, comprueba shaders, herramientas, núcleo y laboratorio en la Mac y compila la versión y las pruebas Android ARM64. Cada grupo imprime su tiempo. Al finalizar se elimina la copia temporal y se comprueba si el índice cambió. Podés comparar la identidad validada con `git rev-parse 'HEAD^{tree}'` tras el commit. Ni los archivos de juego locales ni el dispositivo participan. Para iteraciones individuales siguen disponibles los comandos incrementales.

### Texturas BC7, teclado y parámetros de proceso

La prueba `bc7_12` usa bloques BC7 generados en el PE, con desplazamiento de 512 bytes y paso de fila de 256. Comprobó los 4096 píxeles de dos vistas, lineal y sRGB, de una textura sin tipo. La carga aprovecha los bloques nativos en Vulkan. Se admiten texturas 2D de una capa, un nivel y una muestra, sin uso como destino de color ni almacenamiento. El visualizador remoto aún no acepta BC7. Con siete rondas de 1800 cuadros, las medianas fuera de pantalla fueron 0,3887 ms para `present12`, 0,3942 ms para `textured12-live` y 0,5993 ms para `filter12-live`. Una repetición alternada de Direct3D 11 en 15 rondas dio 0,3957 ms por cuadro contra 0,3982 ms de `7e19727`. La diferencia anterior no se reprodujo de forma consistente.

El teclado admite `MapVirtualKey`, `MapVirtualKeyEx`, `GetKeyNameText` y `ToUnicode` para la distribución estadounidense. Faltan IME y combinaciones Alt con teclado numérico. El PEB ofrece parámetros de proceso normalizados antes de los callbacks TLS, heap y sección crítica. El entorno en UTF-16 se actualiza por entrada. Se verificaron inicio, rutas y User32 con PE independientes.

### R8, RG8 y bloques BC en Direct3D 12

La ruta de lectura de texturas usa las capacidades de cada dispositivo para R8, RG8 y las siete familias BC. Se distingue la creación sin tipo del muestreo con una vista concreta. Las consultas Vulkan se guardan en el dispositivo y la longitud de copia depende de las dimensiones del bloque y del paso de fila. Las pruebas `r8_12`, `rg8_12`, `bc1_12`, `bc4_12` y `bc7_12` compararon 20.480 píxeles. También se probó la transparencia de BC1 y el tratamiento del relleno entre filas.

El proceso de escritorio no inicializa WinRT al consultar la política de un hilo. Se comprobó con el token del proceso actual, un token abierto para consulta y el mismo token tras su cierre. La consulta de rutas largas en el volumen de Black conserva la grafía de los nombres existentes cuando no hay alias. Las pruebas incluyen Unicode, prefijos extendidos y escritura sobre la entrada.

Pasaron 246 pruebas de núcleo y 291 de laboratorio, con dos omitidas en cada suite, y 134 PE. En la comparación de arranque de los parámetros de proceso con `8354745`, 31 rondas alternadas después de dos de calentamiento dieron 4200 frente a 4212 µs en `startup.exe` y 421 frente a 414 µs en `steady.exe`, con los mismos resultados e instrucciones.

### Funciones opcionales, errores de hilo y cadenas de C

La prueba `modules` distingue un símbolo válido de uno ausente en las implementaciones de bcrypt de Black, también por mayúsculas y ordinal. `threads` comprueba que el [modo de error de cada hilo](https://learn.microsoft.com/en-us/windows/win32/api/errhandlingapi/nf-errhandlingapi-setthreaderrormode) sobrevive a una espera, que no altera el modo del proceso y que se rechazan flags inválidos. Las pruebas R8 solicitan 4 KiB de alineación en una textura pequeña y comprueban el rechazo para una que no cabe en el límite.

`byte-sets` ejercita búsquedas por conjunto de bytes, cadenas vacías y caracteres con el bit alto activo. `byte-length` hace 10.000 llamadas a `strlen` con desplazamientos de 0 a 31 sobre 1023 bytes. Para comparar, compilá con `tools/build-probe byte-length` y ejecutá el mismo `target/byte-length.exe` con los dos binarios Black, alternando el orden. Comprobá 102.297 instrucciones, 10.000 importaciones y el resultado 0x99bbf8. Contra la versión de gráficos de `8354745`, las medianas de 21 rondas después de dos de calentamiento pasaron de 23.030 a 2.064 µs en el ensayo inicial y de 32.160 a 3.649 µs en la repetición con el PE de la suite. La búsqueda de terminador ya no necesita construir un búfer UTF-16 y convertirlo a String.

### Trabajo asíncrono, memoria de Windows y números

El planificador cooperativo reutiliza el contexto, la pila y el almacenamiento local de cada trabajador. La prueba `threadpool` mantiene ocupado el único trabajador, cancela ocho tareas pendientes de otro objeto, comprueba que el trabajo en curso continúa y vuelve a usar el mismo hilo para el resto de las 34 ejecuciones. Aún no se admiten grupos de limpieza ni rutinas de finalización personalizadas. La prueba `global` cubre 16 llamadas de memoria fija y móvil, incluidas la conservación de los datos al crecer y la liberación tras descartar un bloque.

La prueba `decimal` comprueba conversiones de 32 y 64 bits con texto estrecho y ancho, formato numérico C, subdesbordamiento y punteros al final del número. Para aislar la conservación de enlaces del traductor se compiló con `-DITERATIONS=4096` y se comparó la misma implementación con y sin la comprobación de destinos de escritura en `vm.rs`. En 21 rondas alternadas después de dos de calentamiento, la mediana pasó de 19.280 a 5.346 µs y los despachos del anfitrión de 118.802 a 49.187. Ambas versiones devolvieron 0x44454331 con 196.678 instrucciones y 24.580 importaciones. Como control frente a `cdec97d`, `byte-length` pasó de 2.201 a 2.248 µs con 20.006 despachos en ambos casos. Estas mediciones corresponden sólo a los programas de prueba en la Mac ARM64.

### Esperas y comparaciones repetibles

`poolwait` verifica el desarme, la señal antes y después del registro, el rearme y el vencimiento de un intervalo relativo de 30 ms. La espera sólo ocupa un trabajador después de recibir la señal o alcanzar el plazo. El planificador actualiza las direcciones de las nuevas pilas antes de transferir el control. `threads` comprueba la lectura del contexto de un hilo en cola también cuando el contador de suspensión es cero. En el planificador cooperativo, sus registros permanecen estables durante la lectura.

Para medir programas deterministas, guardá una copia de Black antes de cambiarlo y ejecutá, por ejemplo, `tools/compare-probes --baseline .local/black-base --samples 21 target/decimal.exe target/byte-length.exe`. Por defecto compara con `target/mac/release/black` y alterna el orden. Rechaza las muestras si varían el retorno, las instrucciones o la cantidad de importaciones, incluso en las dos rondas de calentamiento. Al comparar cambios del propio PE, usá el mismo ejecutable con ambos traductores.

### Reutilizar una compilación verificada en la Legion

`tools/check-staged --keep` conserva el directorio de trabajo con los binarios de las pruebas cuando todas las suites pasan y el índice sigue igual. La salida indica `verified_workspace` y el archivo `.verified-tree` identifica la versión. En ese directorio se pueden ejecutar `tools/android-unit`, `tools/android-probes --reuse-pe` y `tools/legion-cycle`. Usá una ruta absoluta a `DROIDDECKCTL` y al directorio local del CRT. Se mantiene el protocolo de bloqueo de la Legion. El enlace `.local` comparte los registros y la ruta de recuperación de Steam con el proyecto. Usá el directorio de prueba sin editar y descartalo tras verificar el cierre y la restauración.

La prueba `backtrace` comprueba los marcos y el hash de una pila Win64 con metadatos de MinGW. Al investigar excepciones de C++, `BLACK_GUEST_DEBUG=1` puede registrar el nombre del tipo a partir de los [metadatos de excepción de Visual C++](https://devblogs.microsoft.com/oldnewthing/20100730-00/?p=13273/). Sólo se usa para diagnóstico. No se registra el objeto lanzado ni se cambia el flujo de ejecución.

`hdr12` comprueba 1.536 píxeles en RGBA16F y sus equivalentes en RGBA8 tras muestrear la textura. Comprueba también que una solicitud de cero muestras reciba un error de argumento y que la de una muestra respete el paso de fila. La ruta de laboratorio remoto todavía excluye las superficies RGBA16F.

### Coste de capturar la pila

Para repetir la medición en ARM64, compilá `backtrace` con los parámetros de `tools/build-probe` y `-DITERATIONS=2048`. El ejecutable invoca 16.384 veces la captura con distintas combinaciones de límite, salto y hash. Con `tools/compare-probes --samples 21` contra `8491dff`, la mediana bajó de 22.137 a 5.274 µs y los despachos del anfitrión de 399.362 a 32.800. Ambos resultados fueron 0x42545243 con 2.605.068 instrucciones traducidas. El perfil registró cero invalidaciones por importaciones frente a 16.384. Se mantienen las invalidaciones cuando el búfer de marcos o el hash puede sobrescribir código. Como control, la mediana de `threadpool` pasó de 593 a 576 µs, con los mismos 292 despachos.

### Listas de comandos y salida de consola

`device5` recorre interfaces de dispositivo hasta ID3D12Device5 y de listas hasta ID3D12GraphicsCommandList4. Comprueba identidad y referencias, listas cerradas, recursos sin protección y notificación de una o todas las señales. `renderpass12` verifica 4.096 píxeles después de dos pasadas sobre el mismo destino. `immediate12` comprueba escrituras en memoria de GPU, marcadores y lectura después de completar la cola. El soporte de estas interfaces es parcial. Quedan fuera el trazado de rayos, la resolución de muestras en la pasada y la escritura sobre búferes de lectura que permanecen mapeados durante la ejecución.

Las salidas de consola sin lector sólo mantienen su posición y longitud. Las pruebas comprueban ambas con más de 16 MiB y después de redirigir la salida a un archivo. La cuota sigue vigente para los archivos.

### Excepciones de C++, solicitudes de archivo y formato numérico

La opción de diagnóstico anterior sigue siendo independiente del recorrido de [tablas comprimidas de C++ de MSVC](https://devblogs.microsoft.com/cppblog/making-cpp-exception-handling-smaller-x64/). Black busca una captura antes de ejecutar la primera limpieza. `exception4` comprueba un tipo distinto antes del correcto, la captura por referencia, los destructores antes y después de la captura y la restauración de RBX y XMM6. `exception4-bad` exige que el traductor rechace un índice de continuación inexistente. El soporte cubre tipos únicos sin ajuste de herencia. Siguen pendientes las capturas por copia, los relanzamientos y los manejadores anidados. Para funciones estáticas se comprueba la estructura de los mapas. La tabla de funciones por sí sola carece de nombre del manejador.

`iocp` comprueba el rechazo de la solicitud de BypassIO, la consulta de compresión y una escritura y lectura asíncronas por la vía convencional. Los controles se resuelven dentro del sistema de archivos virtual. La implementación no envía operaciones a dispositivos físicos.

`printf` reproduce la llamada a la biblioteca de C que se detuvo en Hades II. Comprueba salida estrecha y ancha, precisión significativa, signos, redondeo y exponentes de dos y tres cifras. En Apple Silicon, con `-DITERATIONS=8192` y 21 muestras alternadas, la mediana del programa bajó de 13.348 a 9.168 µs al conservar enlaces para salidas de datos. Pasó de 65.545 a 16.400 despachos del anfitrión, sin cambiar el retorno 0x43525447. La prueba unitaria comprueba que se invaliden los enlaces cuando la salida toca código ejecutable. El control de captura de pila pasó de 5.053 a 5.051 µs y el de tareas de 526 a 518 µs.

### Conteo de bits, funciones encadenadas y texto

La prueba `popcnt` reproduce la instrucción de Ghost con 4.096 valores de 64 bits y resultado 0x1ffa6. La traducción usa CNT y ADDV de NEON. Las pruebas nativas verifican también 16 y 32 bits, memoria sin alinear, indicadores y el bit de CPUID. Al buscar manejadores de excepción se siguen los registros de función encadenados hasta el principal, con un límite de 32. Para recuperar los registros del llamante se parte del fragmento original.

`printf-text` comprueba la composición de texto en memoria del invitado. En la prueba ARM64 de 41 muestras con `-DITERATIONS=8192`, leer directamente los bytes de las cadenas redujo la mediana de 6.619 a 3.509 µs. `printf` bajó de 9.168 a 6.991 µs. En una primera versión `byte-length` empeoró un 3,9 %. Al evitar la copia del nombre y el recorrido general de importaciones en strlen, la mediana de esta prueba pasó de 1.971 a 1.077 µs respecto del punto de partida. Las variantes mantuvieron los retornos y las cuentas de instrucciones, despachos e importaciones. El control `threadpool` pasó de 537 a 528 µs.

### Consultas de cadenas y lectura de búferes

Con `-DITERATIONS=1024` en `byte_sets.c` y 31 muestras frente a `134f61a`, conservar los enlaces para consultas sin escritura bajó la mediana de 23.025 a 2.395 µs. Los despachos del anfitrión pasaron de 156.674 a 69.654 con 34.816 importaciones y el mismo resultado 0x42595445. Se mantuvo la ruta especializada de strlen. El control `byte-length` pasó de 1.089 a 1.067 µs.

`memory12` crea un búfer de subida de 8 MiB y comprueba las copias en el extremo del búfer al crear recursos con estado COMMON. Se conservan las restricciones de los estados de acceso de la memoria de subida y de lectura. En las pruebas de redondeo SSE y AVX se comprueban registros, memoria, modos inmediatos y MXCSR. Queda pendiente la actualización de las excepciones de precisión e invalidez en MXCSR.

### Presupuesto de la caché de traducciones

Las páginas activas del traductor se cuentan una sola vez aunque tengan varias entradas publicadas. El límite inicial es de 12 MiB y se amplía a 64 MiB cuando vuelven a compilarse 64 direcciones en una ventana de 128 muestras. Se muestrea aproximadamente una dirección de cada 16 y se conservan hasta 8.192 muestras distintas. El segundo límite de 65.536 entradas incluye el peso de los bloques fusionados. La tabla de saltos directos conserva su tamaño. Las páginas de reserva, los metadatos, los búferes del juego y la memoria de vídeo se contabilizan aparte.

Comparación intercalada con `f9756d4` en el M3 Pro, dos rondas de calentamiento por ejecutable y mediana de `elapsed_us`. Usar `tools/build-probe jitset` y `tools/compare-probes --baseline RUTA --samples 13 target/jitset.exe`. Para el segundo caso compilar el mismo ensamblador con `-DBLOCKS=46000 -DROUNDS=4`. Se comprobó la igualdad del resultado, las instrucciones traducidas y las llamadas a importaciones en cada par.

| PE | Muestras | Antes | Después | Compilaciones antes y después |
| --- | ---: | ---: | ---: | ---: |
| jitset | 13 | 224,281 ms | 22,374 ms | 73.741 y 6.147 |
| 46.000 bloques, cuatro vueltas | 9 | 617,215 ms | 172,152 ms | 184.005 y 46.003 |

Hasta la primera petición de Steam de los ejecutables locales, en 13 pares, Castlevania pasó de 120,012 a 119,793 ms, Hades II de 85,134 a 84,924 ms y Ghost de 91,798 a 93,484 ms. Los tres conservaron las instrucciones, las importaciones y el punto de parada. En Ghost la variante con límite fijo de 64 MiB llegó a 66.715.648 bytes activos y se descartó. La versión adaptativa usó 12.582.912 en el mismo punto. Estas medidas sólo cubren el inicio local sin una sesión de Steam.

`buffersrv12` verifica la creación de vistas de búfer RAW, estructuradas y tipadas y la copia de rangos de descriptores hacia un montón visible para shaders. `buffersrv12-oob` comprueba el rechazo de una vista RAW que excede el búfer por 16 bytes. La lectura desde un shader necesita soporte adicional.

### Repetición de un shader D3D11 y dibujo indirecto

Con `BLACK_TEST_SHADER_PAIR=1` una ejecución individual también puede recuperar el primer shader D3D11 de vértices, píxeles o cómputo que no se pudo traducir. La herramienta verifica el hash SHA-256 y la longitud del contenedor antes de guardarlo con permisos privados en `.local/shaders11`. La salida incluye el comando de repetición. Para volver a validar todos los archivos ejecutar `tools/check-embedded-shaders --shader11`. Se comprueba el SPIR-V de cada etapa por separado. La ruta `--pair12` también comprueba el enlace entre etapas.

En la Mac se reprodujo el rechazo de una entrada sin usar con `unused11`. Con `position11` se guardó un rechazo de SV_Position, se repitió el error con el archivo privado y se comprobó la traducción corregida. El programa x64 valida 24.576 píxeles con coordenadas y color interpolado. El segundo ensayo es una hipótesis para el valor de sistema de Castlevania. Las pruebas de textura `sample12-empty` y `bc1_12-empty` reprodujeron el error de Vulkan −3 y comprobaron la primera lectura en dos formatos sin copiar antes todos los texeles.

Se pueden crear firmas independientes para DRAW, DRAW_INDEXED y DISPATCH. `indirect12-draw` e `indirect12-indexed` comprobaron cada uno 36.864 píxeles. ExecuteIndirect lee los argumentos y el contador opcional en búferes de subida al enviar la lista, admite relleno entre registros y conserva los recursos gráficos enlazados dentro del lote. Los casos negativos comprueban límites y sustitución del búfer tras cerrar la lista. Faltan los argumentos escritos por la GPU, el despacho indirecto de cómputo y los cambios de firma raíz en el lote.

Con `tools/compare-probes` y 15 pares frente a `7b31c51`, las medianas de tiempo en el M3 Pro variaron +0,86 % en `triangle12`, −0,74 % en `sample12-heap`, +0,18 % en `triangle` y −0,46 % en `instance12`. Se conservaron los resultados, las instrucciones, las llamadas a importaciones y los retornos al despachador.

### Temporales indexables y capturas de Direct3D 12

El shader de píxeles recuperado de Castlevania pasó la traducción y la validación de SPIR-V en la Mac. Las pruebas sintéticas `indexed_ps` y `fetch_ps` ejercitan el acceso relativo a una tabla de literales y la lectura explícita de texturas 2D. Comprueban respectivamente 24.576 y 4.096 píxeles en Vulkan.

Al activar `BLACK_FRAME_DIR` con una carpeta privada existente en la ruta fuera de pantalla, Black copia sólo las presentaciones seleccionadas. El muestreo en CPU usa la confirmación normal de la GPU. `present12.exe` devolvió `0xd1200708` con 367.379 instrucciones traducidas con y sin capturas. Una variante de 2.050 presentaciones guardó las cuatro muestras de 172.800 bytes cada una. Las variantes RGBA y BGRA dieron los mismos valores RGB.

### Compilación concurrente de PE y pruebas de recursos colocados

Desde `8b8319f`, `tools/check-staged` construye los PE desde el índice a la vez que compila el traductor. Sólo ejecuta `tools/mac-probes --reuse-pe` cuando las dos tareas confirman éxito. Cada árbol se extrae en un directorio privado nuevo. En una ejecución con `8198d22` el ciclo tardó 150,60 s. Con el cambio tardó 71,03 s, incluidos 46,92 s de compilación PE y 12,35 s para comprobar los 166 resultados. Varió la carga de la Mac compartida. Los tiempos de esas dos ejecuciones no aíslan el ahorro del cambio.

`placed12` prueba heaps DEFAULT exclusivos para texturas normales y para destinos de color o profundidad. Comprueba la creación de una superficie de 1920 × 1080 con destino de renderizado y acceso no ordenado, la consulta de su descripción, los límites, el uso después de soltar la referencia del heap y la lectura de 8.192 píxeles. Se validan rangos virtuales y cada imagen tiene su propia memoria Vulkan. Una segunda colocación sobre un rango que sigue ocupado devuelve E_NOTIMPL. La prueba pasó con `0x12002000`.

En el M3 Pro se intercalaron 17 pares contra `8b8319f` sin capturas. Las variaciones de la mediana de ejecución interna fueron −0,04 % en `triangle12`, +0,08 % en `sample12-heap`, +1,16 % en `depth12` y +0,10 % en `memory12`. Se conservaron resultados, instrucciones, importaciones y retornos al despachador. Al activar las capturas, `present4` y `presentbgra` a 1920 × 1080 entregaron muestras RGB idénticas en los cuadros 1, 64 y 512. Cada cuadro registró un borrado, una orden de dibujo y varios colores.

### Vídeo entre procesos y controles

`tools/check-staged --display` usa las compilaciones verificadas para ejecutar también `tools/check-display11 --no-build` y `tools/check-display12 --no-build`. Valida píxeles, consultas, lecturas y respuestas a mandos simulados en dos procesos de la Mac. `BLACK_GUEST_DEBUG=1 tools/mac-lab --no-build --pad` registra cuándo se lee el paquete de XInput. Las pruebas físicas con el juego quedan por separado.

En las pruebas de color y profundidad del receptor se comprobó la lectura de BC1, BC4, BC7, R8, RG8, RGBA16 de coma flotante y D32. El PE `bc7_12-lab` comprueba una textura sin tipo con dos vistas, lineal y sRGB. La sesión debe hacer una única carga de 128 bytes, leer 16.384 bytes, validar 4.096 píxeles y devolver `0xbc701000`. Al conservar la imagen y crear la otra vista al usarla, se eliminó la segunda carga de 128 bytes.

### Interpolación entera, prioridades y pausas de carga

En `d5406ea` pasaron ambos shaders de Castlevania al reproducirlos en la Mac. `varying11` validó 12.288 píxeles con enteros sin interpolación entre las etapas de vértices y píxeles y acceso relativo a búferes de constantes. La ampliación de `placed12` comprueba la llamada SetResidencyPriority y las referencias vivas. Black registra las prioridades solicitadas por asignación y valida el lote antes de actualizarlo. El backend mantiene las asignaciones hasta su liberación y aún no usa estas prioridades para decidir qué memoria expulsar.

El ensayo de conexión local verifica que el receptor autenticado pueda esperar a través de varios intervalos de lectura sin ampliar la espera de respuesta del emisor. Pasaron 168 programas PE, 298 pruebas Rust de la Mac, 347 del laboratorio y las dos comprobaciones de presentación. Cada variante de Rust tuvo dos pruebas omitidas. La verificación aislada con `--display` tardó 73,63 s.

### Banderas en ARM64 y entradas sin uso

En `f2c48bd` se comparó la traducción de banderas con el ejecutable de `7d806c4` mediante 15 pares por programa en la Mac. Las medianas de `elapsed_us` variaron −1,95 % en `decimal`, −0,84 % en `byte-length`, −1,26 % en `byte-sets`, −0,77 % en `jitset`, −1,42 % en `popcnt`, −3,75 % en `frame` y +0,06 % en `x87`. Se conservaron resultados, llamadas, instrucciones y despachos. Son mediciones de los PE de prueba.

Uno de los shaders de vértices recuperados de Castlevania conserva una tangente con máscara de lectura cero. `omitted11` prueba el dibujo con un atributo similar omitido de la declaración de entrada, mientras que `unused11` lo conserva. En ambos casos se validan los píxeles y se comprueba en el SPIR-V que sólo se cargan los dos atributos leídos. Una instrucción que intenta leer el registro omitido falla durante la traducción. El cambio de la firma de vértices se limita a D3D11.

### Repetir la comprobación de una dirección de la Legion

Si la traducción se detiene en una instrucción del ejecutable principal y la copia privada tiene el rango de imagen correspondiente, `tools/legion-cycle` imprime una orden como `tools/check-coverage .local/ghost.exe --at 0x140d2b670`. Se pueden indicar hasta 32 direcciones virtuales del mismo PE con opciones `--at` repetidas. Las direcciones deben corresponder a la copia local.

El análisis usa el generador ARM64 sin ejecutar el PE. Recorre las dos ramas de los saltos condicionales, sigue saltos directos y continúa después de llamadas sin entrar en otras funciones. Se detiene al salir del intervalo de la tabla de excepciones, en transferencias indirectas sin retorno o al visitar 8.192 instrucciones por intervalo. Un intervalo con decodificación incompleta o limitado por presupuesto se identifica en la salida y no se cuenta como completo. Una dirección sin coincidencia hace fallar la orden. Sin `--at` se conserva el barrido lineal anterior.

En la copia de Ghost el emisor acepta `Pushfq` y `Sal_rm32_CL` del mismo intervalo. Una ruta posterior deja una instrucción incompleta al límite del intervalo. En la copia de Hades II se emitieron 242 instrucciones desde el retorno observado de `ldexp`. El análisis no comprueba los destinos de llamadas, los resultados de ejecución ni el avance del juego.

### Rutas de Windows y memoria de las bibliotecas

`tools/check-staged` incluye `tools/check-paths --reuse-mac`. El PE prueba las variantes ANSI y UTF-16 de `PathCombine`, `PathAppend` y `PathFileExists` sobre el montaje del invitado. El cálculo de una ruta UNC es sólo léxico. No habilita montajes de red.

`tools/mac-probes private-heap global stencil11` comprueba la independencia de las reservas privadas, la reutilización de memoria y el esténcil. Los heaps fijos reservan su máximo y confirman páginas al crecer. Los dinámicos añaden regiones de 64 KiB o múltiplos de ese tamaño. Se elige el menor hueco suficiente y se fusionan huecos adyacentes de la misma reserva. La prueba valida la ampliación in situ con y sin memoria disponible, la conservación del contenido al mover y la puesta a cero solicitada por el invitado. La creación admite las opciones predeterminadas y `HEAP_NO_SERIALIZE`. No implementa generación de excepciones por agotamiento ni heaps ejecutables.

En 15 pares intercalados frente a `8d6c15b` con el primer candidato y sin estadísticas activadas, la mediana de ejecución interna varió −2,50 % en `global`, +0,74 % en `threadpool`, +0,85 % en `depth11-state`, −2,06 % en `rasterdraw11`, −0,77 % en `triangle12` y −1,47 % en `sampleline12`. Se conservaron resultado, instrucciones, importaciones y despachos del host. Son pruebas cortas en la Mac.

### Cambios de hilo y llamadas posteriores a un fallo

`rotate` intercala 240.000 instrucciones PAUSE en dos hilos, con valores distintos en XMM2 y comprobación de identidad. Cada hilo mantiene su estado de CPU en una asignación estable y el planificador mueve el puntero. En la Mac, 21 pares contra `bd67f01` redujeron la mediana de 32,525 ms a 10,881 ms con 240.030 despachos del host en ambos casos. Esta prueba concentra los cambios de hilo. En los tramos iniciales que se pueden repetir localmente hasta la llamada a Steam, 13 pares dieron +0,66 % en Castlevania, +0,57 % en Hades II y +0,91 % en Ghost, con los mismos puntos de parada y recuentos de instrucciones e importaciones. Se requieren mediciones en la Legion durante la carga.

`tools/check-coverage --at` muestra las importaciones referenciadas por las llamadas y saltos relativos a RIP y por saltos indirectos desde una función puente. Por ejemplo, en el retorno de Hades II desde la biblioteca de vídeo se detectaron `SetCurrentDirectoryW` y `_aligned_free`. Con el diagnóstico de llamadas recientes, una parada en una importación también produce `compat caller` y hasta 16 nombres `compat reachable_import` a partir del retorno. Este recorrido en el dispositivo está limitado a 256 instrucciones en el primer KiB ejecutable disponible. Indica posibles destinos sin predecir qué rama se tomará.

### Arranque de vídeo y rutas de Direct3D 11

Al probar la DLL local de vídeo de Hades II sin iniciar Steam, se reprodujeron tres interrupciones sucesivas en `HeapSetInformation`, `SetHandleCount` y `REPNE SCASB`. El PE privado que la carga, llama a la apertura de un archivo ausente y la libera devuelve el resultado previsto. No se probó la decodificación de vídeo con este PE. El gestor permite habilitar la [política de baja fragmentación](https://learn.microsoft.com/en-us/windows/win32/api/heapapi/nf-heapapi-heapsetinformation) en heaps dinámicos serializados. Reutiliza por clase de tamaño hasta 256 KiB por heap. Se respeta el [comportamiento heredado de SetHandleCount](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-sethandlecount).

La medición estática de la biblioteca pasó de 61.695 a 61.770 emisiones directas entre 61.780 instrucciones decodificadas. Hay 75 apariciones de medias redondeadas, duplicación de componentes y suma o resta alterna ahora cubiertas por NEON. En el recuento estático se separan las instrucciones que ejecuta el despachador, como `SCAS`, de las emitidas en el bloque. Tres intervalos se descartaron por decodificación incompleta. La función de Ghost que usaba `LAHF` pasó de 50/51 a 51/51. La prueba de banderas incluye `SAHF`.

`tools/check-display11` verifica también cambios de destino de color, muestreo posterior y actualización parcial de un búfer dinámico. El control de geometría comprueba ocho cuadros y 131.072 píxeles por ruta. Para probar la captura de la cadena se usaron `attachment11-swap`, `wait11` y `present12` con `BLACK_OFFSCREEN=1` y un directorio privado distinto en `BLACK_FRAME_DIR` para cada caso.

### Acceso simultáneo de texturas D3D12

`placed12-simultaneous` reproduce una reserva de 32 MiB con el recurso en 0x1d50000. La revisión `2e9589a` devolvió 0x80070057. Al gestionar la opción de acceso simultáneo se conserva el descriptor y la prueba devuelve 0x12002000. El soporte inicial cubre texturas 2D de una sola capa, un nivel y una muestra usadas en transferencias o lectura por shader. Black serializa las órdenes en una cola Vulkan. Las texturas usadas vuelven al estado común al terminar el lote completo de listas, según las [reglas de promoción y decaimiento de D3D12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12).

En `tools/mac-probes placed12-simultaneous r8_12-simultaneous rg8_12-simultaneous` la subida y el muestreo se separan en dos envíos sin barrera intermedia. Las dos últimas pruebas comprueban 4096 píxeles por formato. `tools/check-display12` los verifica también entre procesos, con una subida de 128 bytes para R8 y 256 para RG8.

### Temporizadores, callbacks y coste del despacho

El proyecto local de Unity con `tools/mac-lab --no-build --unity-probe --pad` pasó de pedir `CreateWaitableTimerExW` a solicitar `QueueUserAPC` y después un búfer de cuatro bytes para lectura por shader y acceso no ordenado con vistas RAW. Aún falta comprobar el color de la escena.

`timers` prueba plazos relativos y absolutos, espera múltiple, cancelación y repetición. Los plazos comparten el planificador cooperativo y evitan crear hilos del host por temporizador. No se admiten [rutinas de finalización de temporizadores](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-setwaitabletimer) ni se garantiza resolución física. `alertable` comprueba la [cola de callbacks del hilo invitado](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-queueuserapc), orden FIFO, una suspensión en el callback y reanudación de una espera alertable. Todos los destinos pertenecen a la misma máquina virtual.

El despacho conserva referencias a los nombres importados para evitar asignar y copiar una cadena por llamada. Las pruebas `import-static`, `import-dynamic` e `import-section` ejecutan 120.000 llamadas desde x64. Contra `2e9589a` se midieron reducciones del 16 al 21 % para consultar el identificador del hilo y del 12 al 18 % para entrar y salir de secciones críticas en dos series de 21 pares con el cambio aislado. Para repetir la comparación con una versión integrada se usa `tools/compare-probes --baseline RUTA --samples 21 target/import-*.exe target/rotate.exe`.

### Formatos de entrada, archivos y caché de código

En la escena de Unity, un atributo de un byte y un flujo con paso cero impidieron terminar la configuración inicial de la geometría. `constant11` comprueba los 24.576 píxeles de dos dibujos con un atributo R8 normalizado de posición impar, con distinto desplazamiento de enlace y paso cero. Vulkan verifica el soporte para vértices una vez por formato y dispositivo. El tamaño del flujo se comprueba con el mayor extremo de atributo usado aunque todos los vértices lean el mismo elemento. La escena de prueba llegó después a `SetFileAttributesW` y, con los atributos virtuales, a `TrackMouseEvent`. Las bibliotecas montadas continúan en modo de lectura.

`strftime` comprueba los formatos de fecha de la biblioteca de C, límites y texto UTF-16. `scan` prueba el análisis de números decimales de una versión y de identificadores hexadecimales, tanto con límites explícitos como con terminador. Un ejecutable privado comprobó la ruta completa de búsqueda en ProgramData, la interpretación de la versión, la carga de la biblioteca original de PlayStation y la resolución de dos funciones. Devolvió 42 sin inicializar el SDK.

La invalidación de enlaces registra hasta 128 posiciones usadas, incluidas las secundarias. Al saturarse recurre al borrado completo. En la Mac M3 Pro, al aislar el cambio contra `9253895`, la mediana de 21 pares de `import-flush` bajó de 51,14 a 14,16 ms por 120.000 llamadas. La variación de `rotate` fue inferior al 0,1 %. Para comparar, usar `tools/compare-probes --baseline RUTA --samples 21 target/import-*.exe target/rotate.exe`. Con `BLACK_LOAD_STATS=1`, cada ventana de `compat load_runtime` separa el tiempo transcurrido, la CPU del hilo de traducción y la espera del planificador. También cuenta las salidas a código del host, las importaciones y los borrados completos y totales.

### Selectores x64 y matemáticas de DXIL

`tools/mac-probes segments` reproduce `mov ecx,fs` y comprueba los seis selectores del invitado, los anchos de destino y la conservación de las banderas. Se siguen las reglas de [MOV de Intel](https://cdrdv2-public.intel.com/858447/253667-088-sdm-vol-2b.pdf#page=36) y la distribución de [selectores de Windows x64](https://doxygen.hyperdbg.org/build_2bin_2debug_2_s_d_k_2headers_2_constants_8h_source.html). Leer el selector es independiente de acceder a memoria mediante la base GS.

`tools/check-embedded-shaders --pair12` enlazó y validó los tres pares capturados hasta ahora. El último de Hades II necesitaba seno, valor absoluto, parte fraccionaria, mínimo, máximo y producto escalar de tres componentes. `math66` y `tools/check-display12` comprueban las seis operaciones con HLSL propio y dos referencias de color para 36.864 píxeles. El material del juego queda en la copia privada.

En la escena local de Unity, `TrackMouseEvent` ya permite registrar, consultar y cancelar la salida del cursor del área cliente. La prueba llegó a una textura de profundidad con vistas para muestreo.

### Validación privada junto con el índice

`tools/check-staged --keep --display --replay` verifica los shaders antes de publicar el árbol. La opción adicional lee los DXBC de `.local/shaders11/` y los pares de `.local/shader-pairs/`. Confirma que cada nombre coincide con el SHA-256 del contenido y pasa las rutas como argumentos separados al traductor del índice. Se ejecuta junto a las compilaciones. No incluye las capturas en Git ni necesita la tablet. La opción es voluntaria y falla si se usa sin capturas o si alguna no valida.

La operación de saturación en `math66` se comprueba con valores menores que cero, dentro del intervalo y superiores a uno. En D3D11, `depth11-sample` comprueba la lectura de profundidad tras dejar de usarla como destino. La prueba de rutas comprueba que [las consultas de versión](https://learn.microsoft.com/en-us/windows/win32/api/winver/nf-winver-verqueryvaluea) devuelven direcciones dentro del mismo búfer y que texto ANSI, texto UTF-16 y campos binarios conviven sin sobrescribirse.

### Prueba en lote de programas gráficos Direct3D 12

En la misma colección privada de 41 pares de shaders de Hades II, la versión `ffddf6c` superó 22. Con filas de entrada indexadas, canales empaquetados, tipos de textura, expresiones lógicas y bucles acotados se validaron 40. El último fallo es una selección de píxel con varias condiciones que comparten un destino. El recuento exige validar los dos módulos con `spirv-val`, enlazar las interfaces y validar el módulo enlazado. Los pares aceptados quedan en `.local/shader-pairs` identificados por SHA-256 para `tools/check-staged --replay`. Los programas de los juegos quedan fuera de Git.

`tools/check-shaders` verifica 83 módulos propios. `tools/check-display12` contrasta en Mac tres cuadros de 128 × 96 por ejecutable con los bytes que leyó el invitado y un cálculo independiente de cada canal. Pasaron 36.864 píxeles en `half66` y otros 36.864 en `loops66`. El primero ejercita dos formatos enteros de vértice, un arreglo local con índice variable, conversión de media precisión, producto escalar, raíz y trigonometría. El segundo compara un bucle de 64 vueltas con otro que sale según el color y se limita a 256. Se conserva el rechazo de un límite dinámico sin cota demostrable. Las referencias son el [lector de bitcode de DXC](https://github.com/microsoft/DirectXShaderCompiler/blob/main/lib/Bitcode/Reader/BitcodeReader.cpp) y las [operaciones GLSL de SPIR-V](https://github.com/KhronosGroup/SPIRV-Headers/blob/main/include/spirv/unified1/GLSL.std.450.h).

La prueba de Unity pasa la descarga de una biblioteca desde el hilo que termina y se detiene en `OpenThread`. El PE de bibliotecas verifica las devoluciones de TLS y DllMain, la última referencia y el código de salida del hilo. La salida de un hilo desde una llamada síncrona anidada sigue fuera de cobertura.

### Condiciones compuestas y recepción de eventos

La reducción por subexpresiones conserva el cortocircuito antes de `discard`. La verificación de la colección privada anterior ya pasa en los 41 pares de entrada. Tras eliminar duplicados, el conjunto de regresión local contiene 40 pares distintos. Esta prueba cubre la traducción y el enlace. Quedan por comprobar la creación de cada estado gráfico con sus recursos reales, la presentación en Adreno y el control de la partida.

En el arranque de IL2CPP se identificó la solicitud de `SteamAPI_ManualDispatch_Init` y después la de `SteamAPI_GetHSteamPipe`. Black expone el canal del cliente inicializado y mantiene una copia del evento en memoria del invitado hasta liberarlo. Se comprueban el canal, la entrega en orden, la consulta vacía, los límites de los datos y la liberación al finalizar. Con `BLACK_GUEST_DEBUG` se pueden registrar hasta doce nombres de funciones de Steam no resueltos por proceso.

`OpenThread` crea referencias independientes para hilos del invitado, con permisos y código de salida. La reproducción de Unity en Mac pasó de la apertura del hilo a solicitar la terminación del propio proceso.

Ya se implementó la terminación del proceso actual del invitado sin invocar la terminación del proceso del host. En la prueba de Unity sin mando se completaron 2.397 presentaciones, 53 hilos y la salida esperada 41. Este resultado corresponde al proyecto de prueba propio de Unity. Castlevania sigue necesitando verificación separada.

### Salida WASAPI y contexto de coma flotante

En la Mac, `tools/build-wasapi` genera dos pruebas PE opcionales que requieren una salida de audio real y envían silencio. Después de `tools/mac-build`, ejecutar `BLACK_GUEST_DEBUG=1 target/mac/release/black target/wasapi.exe` y repetir con `target/wasapi-starved.exe`. Ambas devuelven `0xaa000020` tras 32 eventos. La segunda deja de suministrar muestras durante 300 ms para comprobar que la salida se recupera. En Android se usa `tools/android-test` bajo el bloqueo de la tablet. Verificar callbacks, cuadros suministrados, vaciados de búfer y recuperación.

La prueba privada con FMOD Studio y el pool de hilos, sin bancos ni sonidos, completó 120 actualizaciones en 2,217 s con 101.376 cuadros de audio, 191 callbacks y ningún vaciado del búfer en la Mac. La ruta directa de Core sin pool registró tres vaciados en una prueba corta. Esto verifica inicialización y cierre con el dispositivo predeterminado. Quedan por medir la mezcla real y la continuidad del audio de los juegos.

La prueba x64 `fxsave` verifica la capacidad FXSR y la restauración del estado del invitado. Los errores de MXCSR no válido detienen la traducción con diagnóstico. El despacho a SEH de ese caso sigue pendiente.

### Comprobación opcional de la app para la Legion

Con un almacén de claves local existente, `tools/check-staged --keep --display --replay --cache-deps --legion-apk` también compila el ejecutable ARM64 del laboratorio y enlaza, firma y verifica el APK de Direct3D 12 sin conectarse a la tablet. Un error de enlace o de firma impide publicar la carpeta de trabajo. Para la firma se requiere `.local/black-display.keystore` y se conserva la identidad instalada de DroidDeck Black. La opción no genera una nueva identidad.

En la Mac, `--cache-deps` permite reutilizar el decodificador iced-x86 con sus dependencias lazy_static y spin de una verificación satisfactoria. Incluye el ejecutable de laboratorio de Android cuando se compila con `--legion-apk`. La caché privada se separa por manifiesto y archivo de bloqueo. Los archivos se clonan y se comprueban por SHA-256. Si no se pueden clonar o no coinciden, se compila desde cero. El traductor se reconstruye con el índice actual.

La opción independiente `--cache-pe` guarda los ejecutables x64 de prueba después de una verificación satisfactoria en la Mac. La clave incluye los contenidos de `probes/`, el script de compilación, el intérprete de los generadores y la instalación de MinGW de Homebrew. Si cambian o falla la verificación SHA-256 del conjunto, se recompila. Cada ejecución vuelve a probar esos programas con el traductor recién construido, incluso cuando se reutilizan los ejecutables.

### Firmas de código en el formato PE

La política de Black para [WinVerifyTrust](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-winverifytrust) admite la acción genérica V2 sobre un archivo PE con una firma PKCS#7. Comprueba el mensaje firmado, el identificador y el algoritmo del contenido indirecto y el [hash Authenticode del archivo](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format). WebPKI y RustCrypto validan la cadena RSA, su vigencia actual y el propósito de firma de código. Black comprueba además los permisos de firma de la hoja y de las autoridades intermedias.

La única raíz admitida en esta versión es DigiCert Trusted Root G4. El PEM público se obtuvo del llavero raíz de macOS. Su SHA-256 es `552f7bdcf1a7af9e6ce672017f4f12abf77240c78e761ac203d1d9d20ac89988`, contrastado con [las huellas de DigiCert](https://knowledge.digicert.com/general-information/digicert-trusted-root-authority-certificates). La selección es propia de Black, sólo para firma de código y ajena a los archivos aportados por el programa Windows. No instala certificados en el dispositivo. Requiere revisar la confianza y las exclusiones al actualizar la política. Se rechazan las peticiones que exijan comprobación de revocación, las acciones no compatibles y los certificados vencidos, incluso con sello de tiempo. No hay consultas de red.

Para reproducir la comprobación privada, asignar a `BLACK_SIGNED_PE` una lista local separada por dos puntos y ejecutar `cargo test --locked --release --lib verify_local_pe_and_reject_changes -- --ignored --nocapture`. Con las dos bibliotecas oficiales del SDK de PlayStation y Ghost, la llamada de Windows devolvió éxito para cada original y rechazó los cambios de un bit en memoria y las cadenas evaluadas fuera de vigencia.

La prueba x64 `maskmov` cubre cargas y almacenes vectoriales con máscara. En la Mac, los cuatro rangos de FMOD pasaron de 48 a 52 instrucciones traducibles de 52. Al detenerse dentro de una biblioteca, la traza reciente ahora registra la dirección relativa del fallo y la entrada de la función cuando existe información de desenrollado.

### Retorno a un contexto guardado

El ejecutable x64 `longjump` construye una excepción `STATUS_LONGJUMP` y llama a [RtlUnwind](https://learn.microsoft.com/en-us/windows/win32/api/winnt/nf-winnt-rtlunwind) desde una función con información de pila. Comprueba el valor de retorno de 64 bits, el destino, un registro entero y XMM6. Black recorre la pila invitada y conserva los objetos de C++ que estaban vivos en el destino cuando entiende sus metadatos EH4. Restaura el [estado no volátil del búfer de salto](https://learn.microsoft.com/en-us/windows/win32/api/winnt/nf-winnt-rtlrestorecontext). Otros tipos de excepción o tramas que no pueda interpretar detienen la ejecución.

En [WINTRUST_SIGNATURE_SETTINGS](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_signature_settings) Black puede seleccionar la firma principal y consultar el número de firmas secundarias en archivos con una única firma. Si encuentra otra firma, una directiva de criptografía desconocida o un índice distinto del admitido, rechaza la operación.

### Operaciones enteras y muestreo de CPU

`tools/build-probe bits` crea un bucle de desplazamientos de recuento variable y saltos con 35.196.458 instrucciones invitadas. Debe devolver `0x9c9018ce`. En la Mac, `tools/compare-probes --baseline RUTA --samples 31 --warmup 4 target/bits.exe` midió una mediana de 55.575 µs con la referencia 743994f y 51.828 µs al eliminar escrituras redundantes de estado y reutilizar NZCV en condiciones inmediatas. Ambos hicieron seis entradas al despachador anfitrión. Los bloques con un acceso a memoria potencialmente fallido conservan los indicadores anteriores. El resultado mide el bucle sintético.

`BLACK_LOAD_STATS=1` activa el muestreo de bloques por hilo. En Direct3D 11 y 12 se agrupan hasta 120 presentaciones. También se cierra la ventana al completar un cuadro si ya pasaron dos segundos. Si llegan más de 32.768 muestras en una ventana, se conserva una selección aleatoria de todo el intervalo. El contador `dropped` indica cuántas quedaron fuera de esa selección. El muestreo de reemplazo usa un generador independiente para conservar los mismos plazos del despachador. Las líneas `compat pc11` y `compat pc12` identifican el módulo y la dirección relativa de cada rutina. La frecuencia de muestras estima la proporción de bloques de cada función.

Cuando una importación detiene la ejecución, el diagnóstico del llamador admite símbolos estáticos y resueltos en tiempo de ejecución. `reachable_import` corresponde a una rama alcanzable a partir del retorno. `callee_import` identifica una función que podría invocar una de las ocho primeras subrutinas con llamada directa. Se informan hasta 16 nombres distintos. La ejecución real puede tomar otra rama.

### Envío de texturas y datos de confianza

El enlace local de Direct3D 11 y 12 usa Noise KK con ring. Los dos procesos de la misma máquina eligen AESGCM si ARM64 ofrece AES y PMULL. En los demás casos eligen ChaChaPoly. Hay que actualizar juntos el ejecutable y el APK de laboratorio. Si el protocolo o la clave del par difieren, el enlace se cierra.

Para comparar ambos cifrados, ejecutar `CARGO_TARGET_DIR=target/mac-lab cargo test --release --locked --features lab --lib measure_frame_transfers -- --ignored --nocapture`. La prueba reproduce los tamaños aproximados de una ventana de 764 cuadros de Hades II con datos propios. Envía 31 paquetes de geometría y cinco de comandos, con o sin una carga adicional de 4 MiB. Comprueba cada byte y el acuse. Tras cuatro pares de calentamiento alterna el orden durante 32 pares. Cada conexión descarta el primer cuadro y cronometra ocho. En dos series en la M3 Pro el tiempo por cuadro sin la carga extra pasó de 1,36–1,38 a 0,57–0,58 ms. Con la carga pasó de 4,36–4,40 a 1,80 ms. Son tiempos del canal local. No miden la ejecución del juego ni el rendimiento de Android.

En la comparación histórica con ChaChaPoly se utilizó `measure_renderer_link` en lugar de `measure_frame_transfers`. Se verifica el contenido completo de 128 paquetes de 65.519 bytes y se espera un acuse de recibo. En 31 pares intercalados en la Mac, después de cuatro calentamientos, las medianas fueron 11.263 µs con el backend anterior y 6.029 µs con ring activado. La medición incluye el transporte local y la comprobación de datos. Excluye la negociación inicial y la ejecución de Vulkan.

Las consultas [WTHelperProvDataFromStateData](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelperprovdatafromstatedata), [WTHelperGetProvSignerFromChain](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelpergetprovsignerfromchain) y [WTHelperGetProvCertFromChain](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelpergetprovcertfromchain) exponen los datos de la firma principal y la ruta de certificados aceptada durante la verificación. El cierre del estado retira los registros del proveedor. No se admiten consultas de contrafirmas.

### Direcciones y registros ARM64

El emisor suma o resta directamente los desplazamientos de hasta 4.095 bytes cuando la dirección tiene base. La siguiente instrucción puede reutilizar un resultado entero si el registro del invitado ya se escribió en todos los caminos y la primera lectura es adyacente. Las pruebas incluyen direcciones de 32 y 64 bits, saltos, desplazamientos por cero, registros parciales y fallos de memoria.

En la Mac, con cinco calentamientos y 31 pares frente a e5372ca, la mediana del programa sintético de bits pasó de 49.760 a 31.563 µs. La prueba de direcciones pasó de 12.896 a 9.640 µs. Los resultados y el número de instrucciones x64 coincidieron. Los controles de cuadros, decimal, generación de código, vectores y conjuntos de bytes variaron entre −2,22 % y +1,29 %. Estas mediciones aisladas no predicen los FPS de un juego.

En la caché de dependencias anterior, Cargo reconstruía spin, lazy_static e iced-x86 tras restaurar los archivos. En una prueba de `cargo build --release --locked -p iced-x86` con una carpeta de destino nueva, el tiempo que informó Cargo pasó de 2,30 a 0,12 s y marcó las tres bibliotecas como reutilizadas.

### Conversión de números, contrafirmas y ventanas de medición

El programa x64 `decimal` comprueba la posición decimal, el signo, el redondeo de empates y el acarreo en las llamadas de [`_ecvt`](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/ecvt?view=msvc-170) y [`_fcvt_s`](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/fcvt-s?view=msvc-170). El almacenamiento de la versión sin búfer explícito pertenece al hilo invitado. Los destinos que pueden alcanzar código ejecutable invalidan los enlaces. En una prueba aislada de 20.000 iteraciones con ambas llamadas, se conservaron el resultado y las 800.020 instrucciones x64. Al evitar invalidaciones para destinos de datos, la mediana de 31 pares pasó de 15.935 a 11.288 µs y los retornos al despachador de 360.002 a 80.017.

La consulta de contrafirma comprueba el vínculo del sello RFC 3161 con la firma primaria, la identidad de la autoridad de sellado y su cadena. Se admite el subconjunto con SHA-256 y ESSCertIDv2 simple. Se mantiene el requisito de vigencia actual de la firma primaria. Las políticas de confianza desconocidas siguen sin admitirse.

Las ramas del traductor DXBC combinan las componentes definidas en ambos caminos. Se admite un bucle contado dentro de una rama. Las ramas dentro de un bucle, los retornos anticipados y las escrituras indexadas condicionales siguen fuera de cobertura.

### Comparación de texto y operaciones aritméticas en memoria

`tools/build-probe collate rmw-stack rmw-sparse` genera tres ejecutables x64. La prueba `collate` verifica [strcoll](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/strcoll-wcscoll-mbscoll-strcoll-l-wcscoll-l) en la configuración regional C, única admitida por Black. Incluye bytes altos, ceros intermedios y 256 posiciones del primer cambio. Una compilación con `-DITERATIONS=100` hizo 153.607 llamadas y devolvió `0x434f4c4c`. En 31 pares alternados tras cinco calentamientos, la mediana de ejecución pasó de 61.525 µs con la ruta general y comparación escalar a 9.616 µs con despacho directo y grupos de ocho bytes. La comprobación usa el mismo número de instrucciones invitadas en ambas versiones.

Las dos pruebas `rmw` agrupan cinco operaciones OR por iteración. Devuelven `0xc6c3104235cd3c00` tanto sobre la pila como sobre memoria de VirtualAlloc. Frente a 2b1b6b1, en 25 pares alternados en la Mac, el tiempo mediano de la pila pasó de 28.217 a 21.623 µs y el de memoria mapeada de 38.489 a 29.294 µs. Reutilizar la dirección calculada permite verificar el permiso antes de modificar los indicadores. El índice adicional de vistas restringidas ocupa 14 KiB por VM. Una variante con relectura inmediata de otro ancho dio 34,92 y 34,91 ms. Son pruebas sintéticas.

En [puertos de finalización](https://learn.microsoft.com/en-us/windows/win32/fileio/i-o-completion-ports), las lecturas con datos de un archivo instalado abierto con FILE_FLAG_OVERLAPPED, asociado a un puerto y sin evento, pueden devolver ERROR_IO_PENDING. El búfer de destino recibe una sola copia. El estado y los bytes de la operación se publican al retirar la notificación. Los paquetes de PostQueuedCompletionStatus mantienen su valor opaco.

### Texturas pequeñas R16G16 de Direct3D 12

`rg16_12-typed` crea una textura R16G16_UNORM de 32×32 con una alineación de 4096 bytes a partir del segundo bloque de una reserva de 64 KiB. `rg16_12` usa el mismo tamaño y comprueba dos vistas de R16G16_TYPELESS, FLOAT y UNORM. Se consulta el soporte de Vulkan para ambos formatos y para la imagen mutable. Las pruebas escriben filas de 128 bytes con paso de 256 y comprueban 4096 píxeles. Las versiones de `tools/check-display12` verifican también el envío entre procesos. La primera prueba con dos vistas envió 8192 bytes en dos cargas. Al identificar el recurso original y seleccionar la vista en el receptor se envían 4096 bytes una sola vez.

Se probaron dos cambios en la generación de código ARM64 que quedaron fuera de esta revisión. Una variante de MOVN bajó el tiempo de un bucle con enteros independientes en un 13,6 % y aumentó el de otro con dependencias en un 13,6 %. Compartir una constante entre los dos destinos de un salto condicional redujo el número de instrucciones emitidas pero aumentó el tiempo de la prueba de bits en la Mac.

### Verificación de copias y presentación en cola

El PE `rg16_mips12` reproduce en 0fe7c91 un rechazo de COPY_DEST desde COMMON. Tras aplicar las [reglas de promoción y decaimiento](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12#common-state-promotion) se verifican 5461 texeles de siete niveles R16G16_UNORM en dos envíos. La variante `rg16_mips12-state` exige que se rechace una lectura sin barrera tras una escritura en la cola directa. Al terminar el envío solo se revisan las superficies utilizadas. El estado sigue siendo de recurso completo. No se admiten cambios independientes de cada nivel.

La caché de presentación D3D12 conserva el presupuesto inicial de 256 entradas y 256 MiB. Si el lote actual o las imágenes que solo existen en la GPU impiden el desalojo, se amplía el límite alcanzado hasta un máximo de 1024 entradas y 768 MiB. El registro de crecimiento incluye consumo y lote. No se reserva el presupuesto por adelantado.

`BLACK_LAB_BUFFERED11=1` permite probar una tercera imagen de presentación en la conexión de laboratorio D3D11. El juego sigue viendo la cantidad de búferes solicitada. En `tools/check-display11` los ocho cuadros de `wait11` a 1920×1080 coincidieron byte a byte entre ambos modos y se verificó la misma secuencia de mando.

`tools/steam-test` comprime informes de 192 KiB en adelante para evitar truncar el final en el transporte. Si el resultado comprimido no cabe en la salida estándar, se lee en fragmentos desde el directorio privado de la prueba. Al superar los 8 MiB se omiten líneas intermedias y se indica en el informe.

### Volúmenes R8 y operaciones de 32 bits

El descriptor de `volume_r8_12` reprodujo el error de Ghost con e4b410c. Comprueba las 64 capas de un volumen R8_UNORM de 64×64 con paso de fila de 256 bytes, desde un recurso colocado en COMMON hasta una lectura de 65.536 palabras, es decir, 262.144 texeles. `samplevolume_r8_12` verifica los 4096 píxeles de una lectura del shader con coordenadas (u, v, u) y canales G y B en cero, A en uno.

En la Mac, `gpr-tables` pasó de 28.554 a 25.970 µs de mediana en 25 pares al omitir recortes redundantes en operaciones de 32 bits. El resultado verificado es 0x95cf8f0f. En la misma tanda bajó el tiempo de la prueba de bits un 4,33 % y el de saltos un 11,28 %. Un control de constantes tardó un 1,36 % más. Las cargas parciales desde posiciones con escrituras de 64 bits se descartaron por su efecto en el control de direcciones.

En Apple M3 Pro ARM64, la memoria directa de A1 frente a `feebac9` dio 402,92→301,10, 26,76→26,53, 35,88→33,27, 23,67→23,79 ms de CPU de usuario en `tools/check-heavy`, `gpr-tables`, `bits` y `rmw-stack`, respectivamente (medianas de nueve pares alternados, mismos resultados y pasos). Las instrucciones ARM emitidas por instrucción x86 traducida pasaron de 29,56 a 8,40, de 10,83 a 9,19, de 8,90 a 8,59 y de 26,81 a 10,21. En `tools/bench-core`, `imports` dio 18,61× el costo nativo. Al cambiar las búsquedas en árboles por índices de permisos y páginas con código, el costo por llamada con el mismo PE bajó de 88,91 a 77,40 ns (15 pares de 210.042 llamadas, incluido el bucle invitado).

El direccionamiento directo no aísla al anfitrión de direcciones invitadas fuera de la reserva.

### Salidas de Unity y tráfico de geometría

En el shader de vértices que se encontró al confirmar el botón, la firma OSGN conserva tres TEXCOORD pero solo declara los registros 1 y 3. El segundo tiene todos los bits de [ReadWriteMask](https://learn.microsoft.com/en-us/windows/win32/api/d3d11shader/ns-d3d11shader-d3d11_signature_parameter_desc) activos. Se omite esa salida de usuario sin renumerar la siguiente. Se mantiene la comprobación de salidas de sistema y componentes que el código debe escribir. La captura generó un módulo de 1049 palabras que pasó la validación SPIR-V.

En el laboratorio D3D12 se selecciona el intervalo de vértices de cada dibujo al enviar el lote. Se consultan entonces los índices mapeados y se conserva la vista completa si el último vértice solo ocupa parte del paso. `BLACK_LOAD_STATS=1` emite `compat geometry12` para comparar el tamaño de las vistas combinadas con los bytes seleccionados y los realmente enviados. La prueba sintética con 37 dibujos pasó de 1.048.448 bytes y 17 paquetes a 7104 bytes y un paquete. Las mediciones del juego deben tener en cuenta también el coste de leer los índices.

`tools/check-staged --display --legion-apk` ejecuta las pruebas gráficas cuando terminan las compilaciones para la Mac y los PE. La APK de laboratorio comparte las dependencias de Cargo con la compilación de consola de laboratorio en target/lab mientras se ejecutan las pruebas de Android en el directorio habitual.

### Validación de la primera escena y de los shaders de Ghost

Se reprodujo el estado gráfico de Hades II con `tools/check-pipeline12`. Con el cambio de rasterización acepta el triángulo de una muestra con MultisampleEnable, manteniendo el rechazo de cuatro muestras. El par de Ghost que fallaba por SV_VertexID y rawBufferLoad.f32 se enlazó y validó. `probes/dxil/README.md` describe la prueba propia con ReadOnly ByteAddressBuffer.

`volume_r8_12-uav` comprueba la creación y tres descriptores de vista de escritura en 3D, con el tamaño explícito, hasta el final y con la vista predeterminada. La prueba de ida y vuelta usa copias. Se distingue la capacidad Vulkan de crear una imagen de almacenamiento de la capacidad de ejecutar un shader que escriba en ella. El despacho de escritura y el borrado de ese volumen continúan rechazándose.

Con `--replay` la validación de capturas se realiza antes de las compilaciones largas. En caso de error se conserva el nombre local de la captura fallida y el diagnóstico de la etapa correspondiente en el resumen.

### Superficies HDR y mezcla escalar

En ff4a649 el ejecutable de prueba con una textura R11G11B10_FLOAT de 768×768 y permisos de destino y escritura reprodujo el fallo de CreatePlacedResource de Ghost. Con soporte para ese formato, `placed12` y `placed12-simultaneous` comprueban las 36 páginas de 64 KiB, la asignación y los campos devueltos. `hdr12-packed` borra y dibuja dos triángulos recortados en 48×32, muestrea la textura en un segundo pase y contrasta tanto los 1536 valores empaquetados como los 1536 píxeles RGBA8. La prueba incluye valores negativos que se limitan a cero, colores mayores que uno y alfa implícito de uno. La vista UAV admite creación. No se anuncian operaciones de cómputo para este formato.

`mix-sse` recorre un millón de muestras con 14.000.051 instrucciones x64. Al conservar los escalares de XMM en registros ARM dentro de cada bloque y escribir los cambios al estado en cada instrucción, una comparación de 31 pares después de cinco de calentamiento en M3 Pro pasó de una mediana de 12.713 µs a 5445 µs, con retorno 0x69c61c10 en ambos casos. Los controles `lanes` y `bits` variaron +1,07 % y +0,20 %. Son tiempos del ejecutable de prueba.

`tools/frame-stats --windows LOG` separa las ventanas de cada tramo entre pulsaciones. Cuando los contadores de geometría coinciden en número y último cuadro con los tiempos, muestra cuántos cuadros tienen datos y calcula los bytes por cuadro de vistas, selección, envío y texturas sobre ese subconjunto.

El estado de cuatro muestras con calidad cero de la primera escena de Hades II se reproduce mediante `tools/check-pipeline12`. El número de muestras se conserva en la caché de estados. `depth12-variant` prepara la variante de cuatro y luego comprueba 4096 píxeles con la de una. `depth12-mismatch` verifica que un dibujo con un destino de una muestra y un estado de cuatro se rechace. Aún falta la ejecución sobre destinos multisample.

### Dibujo procedural, cuatro muestras y reutilización de enlaces

`vertexid11` comprueba un shader DXBC de modelo 4 sin atributos ni búfer de vértices. Dibuja dos mitades de una imagen de 64×64, una con Draw y otra con DrawIndexed. Tanto el invitado como el receptor comparan 4096 píxeles. El desplazamiento de la primera posición o la base de los índices se aplica a las vistas que leen datos de vértices. Se rechaza una base negativa con atributos de vértice.

`depth12-msaa4` dibuja con profundidad D32 a cuatro muestras y resuelve a una superficie de una muestra. Su variante de pantalla envía además una resolución al búfer de presentación. Se comprueban 4096 píxeles por destino. `hdr12-msaa4` usa RGBA16_FLOAT, resuelve antes de muestrear y comprueba las dos representaciones. Los tres estados capturados en Hades II pasan la validación. La compatibilidad de las superficies de cuatro muestras depende del controlador. No se admiten texturas multisample como entrada de shader. Para Ghost, `placed12` comprueba también el formato R8 con tres páginas de 64 KiB. Se admiten la creación de la vista de escritura y el renderizado. No se admiten escrituras de cómputo en R8.

En M3 Pro, 31 pares después de cuatro de calentamiento dieron −6,30 % en `gated-sse`, −5,54 % en `bits`, −2,47 % en `rmw-stack` y +2,1 % en `frame` al simplificar comparaciones y saltos cercanos. Por separado, `import-aligned` pasó de 13.478 a 10.078 µs y de 307.506 a 110.021 retornos al anfitrión al conservar enlaces cuando la llamada solo modifica datos. Los controles de importaciones conservaron la cantidad de retornos y variaron entre +0,05 % y +1,71 % en tiempo. Se comprueba también que al reciclar reservas alineadas se invaliden los enlaces si se reescribió código en el prefijo o el sufijo.

### Dibujos grandes, formatos de color y consultas del CRT

`textured12-large` lleva un dibujo de 38.169 índices de 16 bits a la ruta de pantalla. Empieza en el índice 3, aplica base −1 y coloca los dos triángulos visibles al final. La verificación con mando simulado coteja los 532.480 píxeles de ocho cuadros. Cada dibujo admite hasta 2²⁰ elementos y la suma se limita a 2²⁹ por lote. Las comprobaciones de rangos permanecen activas para índices de 16 y 32 bits y dibujos sin índices.

`hdr12-rgb10` y `hdr12-r16` verifican el resultado de limpiar, dibujar con recorte, muestrear y leer 1536 píxeles por representación en R10G10B10A2_UNORM y R16_FLOAT. R16_TYPELESS requiere una vista explícita R16_FLOAT. El catálogo de capacidades usa 64 bits. La disponibilidad de almacenamiento de esos formatos no implica soporte de escrituras de shader. El traductor DXIL emite salidas de color de uno a cuatro canales, redondeo hacia menos infinito y raíz cuadrada recíproca. Pasaron 42 parejas D3D12 y 17 shaders D3D11 capturados.

Las consultas puras del CRT sobre clases de caracteres pueden devolver el resultado sin recorrer la tabla de memoria. En M3 Pro se compararon 31 pares tras cuatro de calentamiento. `import-ctype` pasó de 74.934 a 10.919 µs con 256 regiones, y de 18.641 a 9739 µs en la variante compacta. Los controles de importaciones estáticas, alineadas e invalidación variaron menos del 0,5 %.

### Esténcil en D3D12

`depth12-stencil` usa una superficie D32S8 de una muestra, caras con operaciones distintas y referencia dinámica mediante OMSetStencilRef. Las máscaras del PSO y la referencia por dibujo se aplican sin crear otro pipeline Vulkan. Once dibujos produjeron los 4096 píxeles esperados, tanto en el ejecutable local como con el receptor de pantalla. El registro pso12-v3 conserva las operaciones y máscaras. Cuando un registro anterior solicita esténcil, `tools/check-pipeline12` informa que faltan esos datos.

En M3 Pro, la mediana de `filter-sse` en 101 pares bajó de 7327 a 7144 µs (−2,50 %) al ajustar el ancho de las cargas SSE escalares y omitir escrituras intermedias entre operaciones de registros. La prueba conserva un resultado fijo calculado sin contracción de punto flotante.

### Pasadas de profundidad y texturas de dos canales

`depth11-only` y `depth11-sv` comprueban que una pasada con solo el búfer de profundidad no altera el destino de color y que se puede volver al búfer de la cadena de intercambio. Cada prueba compara cuatro lecturas y el cuadro presentado de 4096 píxeles. Se validan dos shaders DXBC que escriben SV_Depth, con y sin salida de color. La selección sin color solo es válida para dibujar si hay profundidad vinculada.

`placed12` reproduce la reserva exacta de 128 páginas de 64 KiB para RG8 de 2048×2048 con permiso de renderizado. `hdr12-rg8` y `hdr12-rg16` comprueban la representación de los píxeles y su muestreo tras dos dibujos con recorte. R16G16_TYPELESS y R16G16_UNORM mantienen las capacidades de lectura anteriores.

La recuperación de muestras DXIL admite la ruta privada compartida por las compilaciones de verificación. Se comprobó con 15 muestras sintéticas de 95.972 bytes en total. El directorio de diagnóstico debe ser privado y no admite enlaces.

### Perfiles por intervalo, salida y recursos con capas

`tools/frame-stats --threads --frames 7693:7893 LOG` selecciona solo ventanas completas dentro del intervalo inclusivo. Se conservan las divisiones por pulsación. La proporción de cada hilo cuenta muestras de bloques del invitado, no tiempo. El muestreador informa como máximo cuatro hilos por ventana. Los restantes se agrupan como `other`, y la proporción de un hilo omitido en alguna ventana representa un mínimo.

`crt-exit` comprueba el orden del destructor TLS y de las funciones de salida, el registro de un callback durante la limpieza y la salida rápida con el código de 32 bits elegido por el último callback. `array12` reserva 96 MiB de RG8 en doce capas de 2048 × 2048. En un segundo recurso de 64 × 64 comprueba las 8192 muestras de las capas 2 y 11 tras dos borrados y transiciones independientes. Cada capa dispone de una imagen separada, con una sola reserva lógica y vida útil compartida. El enlace de un array completo para lectura en un shader y el dibujo sobre varias capas a la vez quedan pendientes.

El nuevo par D3D12 requiere `dx.op.dot4.f32`. Al traducirlo se validaron 43 de 43 pares, con validación SPIR-V de las etapas y el enlace.

El JIT mantiene el presupuesto de bloques en x20 y el total de instrucciones en x21 entre saltos encadenados. Al volver al anfitrión se publican ambos contadores, incluidas salidas por PAUSE, memoria modificada, límite y fallo parcial. En M3 Pro, 31 pares de `filter-sse`, `gated-sse`, `mix-sse` y `bits` variaron −7,15 %, −10,50 %, −29,19 % y +3,11 % en la mediana.

### Copias de texturas D3D11 y R16_UNORM

`blankmips11` y `blankmips11-bc1` comprueban una copia de cinco niveles con uno escrito, destino prellenado y actualización parcial desde otra textura sin datos. El receptor rechazaba la fuente y Vulkan local devolvía −3. Ahora se rellenan solo los niveles y capas ausentes antes de la lectura. Para BC se reutilizan bloques de ceros dentro del lote. Una fuente completamente inicializada conserva una copia y dos barreras. La prueba de pantalla verificó 422 lecturas de 39 programas, 3.178.152 bytes y cinco rechazos previstos.

`placed12` comprueba la reserva exacta de 32 páginas de 64 KiB para R16_UNORM de 1024 × 1024 con permiso de escritura sin renderizado. `hdr12-unorm16` verifica saturación, redondeo, recorte, muestreo y lectura. R16_UNORM tiene sus propias capacidades de Vulkan. La ejecución de escrituras UAV de este formato en shaders sigue pendiente.

### Índices de descriptores y texturas enteras

`raw12-heap` y `raw12-heap-lab` comprueban índices uniformes de textura 2D y sampler en DXIL. Se conserva el espacio de registros al construir la firma. La lista captura los identificadores y las generaciones de los heaps. Al ejecutarse se leen los índices desde un búfer de carga RAW con dirección derivada de constantes. Se rechazan direcciones desalineadas, vistas caducadas y selecciones fuera de los límites. El caso de pantalla verifica dos cargas de textura de ocho bytes y los 4.096 píxeles de salida.

`placed12` incluye las 32 páginas de 64 KiB requeridas por la textura R8_UINT de 1920 × 1080. Solo se habilitan la reserva y las transferencias 2D si Vulkan admite el uso de almacenamiento y copia. Siguen sin habilitarse su uso como destino de color, el muestreo flotante y las escrituras desde shaders.

`tools/check-staged --cache-pe-incremental` permite reutilizar pruebas individuales tras un cambio parcial en los programas x64. Se verifican las órdenes de compilación, el compilador, los generadores y las dependencias. Las recetas sin una lista de dependencias comprobable se recompilan. El primer ciclo crea la caché después de validar las pruebas y comprobar la identidad del índice.

### Texturas con capas y niveles BC

`miparray12` pide una región de 0x880000 bytes, alineada a 4096, para una textura BC6H_UF16 de 256 × 256 con 102 capas y seis niveles. Las transferencias usan un solo VkImage y conservan por separado el estado de cada uno de los 612 subrecursos. Se comprobaron las vistas de arreglo y de 17 cubos, las copias en orden inverso de ocho niveles escritos y la lectura de un noveno sin inicializar. Se compararon 38.304 palabras de 32 bits. Queda pendiente consumir esas vistas desde un shader.

En las pruebas de presentación `present11` y `present12`, el contador de CPU por hilo atribuyó el 100 % al único hilo invitado en las ventanas completas. La ejecución usó `BLACK_OFFSCREEN=1 BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1`.

`resinfo11` consulta dimensiones y niveles desde tres vistas distintas de una textura 2D. Compara los 256 píxeles de cada una de nueve imágenes, incluyendo tres consultas fuera de rango. El traductor admite resultados enteros y flotantes y omite el control de rango para el nivel cero inmediato. La reproducción local de los 19 shaders de Direct3D 11 incluye el que solicitó esta consulta durante la carga de Castlevania.

`linelist12` alterna listas de triángulos y líneas con los mismos shaders. La topología forma parte de la clave del programa y de la caché de Vulkan. En `linelist12-lab` se verificaron los 4096 píxeles recuperados y la imagen presentada, permitiendo las dos coberturas válidas en los cuatro extremos. La reproducción del registro de Ghost de las 15:32 aceptó ambos estados de líneas entre los 44 estados distintos que se habían rechazado. Siguen rechazados 42. La comprobación de estado fijo no implica que se puedan traducir todos sus shaders.

`tools/frame-stats --pacing --threads LOG` informa p50, p95, p99 y máximo en ms por intervalo de presentación, junto con los conteos por encima de 1/30 s y de 100 ms. Requiere registros de esta versión con `BLACK_LOAD_STATS=1`. Para atribuir CPU por hilo se agrega `BLACK_LOAD_THREADS=1`. Se comprueban tanto el número de intervalos como su suma antes de calcular percentiles. La medida refleja el momento en que Black termina cada presentación. El compositor puede mostrar esos cuadros a otro ritmo.

En las lecturas enteras de un byte, el JIT reutiliza la traducción de dirección durante una misma entrada al código ARM. Se mantienen dos intervalos, uno para direcciones con índice y otro sin él. Cada intervalo está limitado a 64 KiB y a la alineación común de todos los inicios y tamaños de vistas consultados hasta la primera coincidencia. Se comprueba la dirección completa y se lee de nuevo el byte. Cada entrada comienza con ambos intervalos vacíos. Los PE `cmp-bytes`, `decode-bytes` y sus variantes dispersas ejercitan esos accesos. `walk-bytes` fuerza un cambio de bloque cada vez.

`tools/check-staged --cache-pe-incremental` separa las recetas que no tienen rutas de inclusión generadas. Para reutilizarlas sigue comprobando el compilador, argumentos, fuente y cabeceras compartidas. Si el compilador reporta que una de esas recetas usó alguna cabecera de `target/`, no se guarda. La selección de pruebas a ejecutar no cambia. Los archivos de recursos RC y de exportaciones DEF se comprueban para la suite completa. Las recetas que consumen objetos o bibliotecas se recompilan al cambiar esos archivos. Una receta simple de C o ensamblador sin esas dependencias conserva su propia caché. En una prueba con 584 ejecutables, editar un recurso reutilizó 563 y compiló 21 en 3,92 segundos contando la selección. Se compararon todos los archivos y solo cambió gdi.exe.

`tools/check-pipeline12` sigue leyendo las tres primeras versiones del registro. Para los estados rechazados con dos a ocho salidas, `pso12-v4` conserva los formatos de las demás vistas de color y la mezcla y máscara de cada una cuando son independientes. Las ranuras inactivas, el relleno y las direcciones se excluyen. No se habilita el dibujo simultáneo en varias superficies.

Con `BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1`, `tools/frame-stats --threads` incluye invalidaciones por cuadro y las que saturaron el registro de enlaces. Se muestran los cuatro sitios con más borrados completos de cada ventana en el registro original. Los totales por sitio que se suman en el resumen son mínimos observados porque un sitio puede quedar fuera de los cuatro primeros. Antes de la primera presentación no se registran sitios.

En `present12` sin pantalla se verificaron 1681 intervalos. Al conservar enlaces del JIT en consultas de estado, sincronización de fences y restablecimiento y cierre de listas, las invalidaciones pasaron de 8,99 a 2,00 por cuadro. La ejecución de listas, las llamadas con salidas en memoria del invitado y Present siguen invalidando. La reducción de invalidaciones en este PE no cuantifica una mejora de FPS en un juego.

`miparray12-rgba16` reproduce la reserva de Ghost con seis capas, ocho niveles y formato RGBA16_FLOAT de 256 × 256. El PE reserva 4 MiB con alineación efectiva de 64 KiB y comprueba los descriptores de arreglo y cubo, una vista UAV por defecto y otra sobre tres capas del último nivel. Cambia al estado de acceso desordenado y comprueba en orden inverso 305.872 palabras de 32 bits, incluyendo un nivel sin escribir. El adaptador debe admitir almacenamiento, muestreo y transferencias para una misma imagen Vulkan. La capacidad sigue separada de la lectura o escritura tipada de UAV desde un shader.

`descriptor-copy12` alterna de uno a cuatro descriptores en 50.000 llamadas adicionales a CopyDescriptorsSimple. Se conserva el enlace cuando toda la copia se dirige a datos. El tamaño de cada entrada se comparte con la ruta de escritura. Las consultas WASAPI de tamaño y relleno comprueban cuatro bytes de salida y GetBuffer comprueba ocho. ReleaseBuffer consume la muestra sin escribir en el invitado. La prueba de límites verifica también un solapamiento de un byte y un conteo con los bits superiores del registro distintos de cero.

Los PE `miparray12-rgba32f`, `miparray12-rgba32u` y `miparray12-rgba32i` comprueban por separado los formatos de cuatro canales de 32 bits en punto flotante, entero sin signo y entero con signo. Cada uno reserva 0x880000 bytes alineados a 64 KiB para 102 capas de 64 × 64 con seis niveles. Se comprueban 38.304 palabras por PE, incluida la lectura inicial de un nivel sin escribir. Se conserva la validación de capacidades por formato y la restricción sobre el uso de las vistas desde shaders.

### Lecturas de cuatro bytes en ARM64 y niveles UAV

Las instrucciones de carga entera y SSE de cuatro bytes y las de un byte comparten dos intervalos de lectura en ARM64. Se invalidan al salir del código enlazado. La entrada solo se conserva si las cuatro posiciones pertenecen al mismo intervalo de vistas. Las pruebas `pcm-filter`, `pcm-filter-sparse` y `pcm-filter-split` recorren dos anillos de muestras en memoria principal, una reserva y dos reservas respectivamente. Las tres deben devolver `0xaaa0cf3a`. Para medir el coste de los fallos de caché conviene incluir también `walk-bytes` y `cmp-bytes-sparse`.

`mip12-rgba16` comprueba una textura con permiso UAV de una capa RGBA16_FLOAT de 512 × 512 con cinco niveles, incluidas las vistas de textura y la lectura de un nivel sin escribir. El resultado esperado es `0x120aa800`. Esta prueba verifica las transferencias y la creación de vistas. Falta ejecutar el acceso desde un shader.

### Pasadas D32 sin destinos de color

`depth12-only` y `depth12-only-lab` verifican escritura de profundidad sin shader de píxeles, con un solo DSV D32_FLOAT de una muestra. La segunda pasada compara la profundidad y produce ocho franjas de ocho píxeles. Se prueban el sesgo constante y el de pendiente, incluyendo la separación de estados de la caché. Siguen fuera los pases sin recorte, con stencil o con shader de píxeles y sin destino de color. El registro de diagnóstico `depth_pass12` incluye la presencia y longitud del shader de píxeles para diferenciar esos casos sin recoger punteros.

### Cómputo DXIL 6.6 y derivadas de píxel DXBC

`csheap12` y `csheap12-lab` recorren cinco despachos con una constante en b14 y una vista de bytes en t1 del espacio 1. Los índices uniformes del heap se resuelven desde dos palabras de esa vista. Se conservan las diferencias de espacio, registro, offset y tipo de vista en el plan usado por la caché. Las pruebas comprueban 10.240 píxeles leídos desde dos destinos alternados. Los casos `alignment`, `offset`, `index` y `view` deben rechazar la operación. En esta ruta se admiten texturas 2D de entrada con lectura en el primer nivel sin desplazamientos, y escritura de cuatro canales en una UAV RGBA8 del primer nivel. Los índices no uniformes, los heaps de muestreadores y otros bits de capacidades de cómputo quedan fuera.

En una prueba local con una muestra privada de Ghost se validó SPIR-V 1.0 para un grupo de 8 × 8. En la GPU de la Mac, cinco despachos sobre texturas de prueba de 64 × 32 produjeron los 10.240 resultados esperados, incluida la zona donde la lectura cae fuera de la textura. El repositorio contiene el shader de prueba propio y sus controles. La muestra del juego solo se usa localmente.

Las instrucciones DXBC 11 y 12 de fragmentos se emiten como OpDPdx y OpDPdy. `derivative11` comprueba 4.096 píxeles con dos escalas de geometría, máscaras parciales y componentes permutadas. Se verificó también la traducción de la muestra de Castlevania que usa las dos instrucciones. La validación sin Vulkan en la Mac vuelve a compartir la comprobación de vértices por primitiva con el receptor de pantalla.

`tools/build-probe semaphores` reproduce 1.024 rondas de 36 altas y cierres de semáforos. Devuelve `0x9000` y ejecuta 73.728 llamadas de Windows. En la M3 Pro, `tools/compare-probes --samples 31 --warmup 3` midió una mediana de 15.876 a 12.574 µs y de 297.986 a 147.466 despachos al conservar enlaces ARM. Se comprueba que el campo de error del hilo no se superponga con código ejecutable. El cierre solo recibe este tratamiento si el objeto pertenece al subsistema de sincronización. Cerrar un archivo puede completar E/S pendiente y escribir en otra dirección del invitado.

Las llamadas D3D11 que enlazan texturas, constantes, muestreadores, vistas de cómputo y destinos de dibujo o fijan el área visible leen los parámetros del invitado y actualizan el estado del anfitrión. Pueden conservar enlaces. La prueba de semáforos mide el cambio de CPU de forma aislada. Para evaluar ambos cambios juntos en una carga de Unity, comparar `tools/frame-stats --jit --threads --pacing --frames INICIO:FIN LOG` en el mismo tramo y revisar los sitios de invalidación con `compat linksite11`.

`semaphores-sparse` repite la misma prueba tras reservar 256 regiones independientes. Después de una llamada importada, Black comprueba la identidad de la última revisión publicada de las regiones y los rangos ejecutables y la longitud de la memoria de respaldo. Al editar uno de los dos conjuntos se separa su revisión de la que conserva el traductor. Así se evita comparar cada región cuando nada cambió. También se prueban el cambio entre imágenes distintas, las vistas superpuestas y los cambios de permisos, orden y límites del código.

En 21 pares tras dos rondas de calentamiento, con c7cae3f como referencia, la mediana en la M3 Pro pasó de 29.052 a 13.753 µs con las 256 regiones y de 12.967 a 12.998 µs sin ellas. No variaron los resultados ni los despachos. Las cifras corresponden a las pruebas de semáforos y no predicen los FPS de una partida.

### Objetos de sincronización y modo de pantalla

Consultamos el [índice de sincronización de Wine](https://github.com/wine-mirror/wine/blob/master/dlls/ntdll/unix/sync.c#L519-L615) y la [lectura de modos de escritorio](https://github.com/wine-mirror/wine/blob/master/dlls/win32u/sysparams.c#L2445-L2468). Black usa implementaciones propias en Rust. El índice aprovecha las 4.096 posiciones espaciadas de cuatro en cuatro que ya asignaba Black. Los identificadores originales de hilo tienen otra numeración y se mantienen aparte. Cada espera conserva su referencia al objeto incluso al reutilizar la posición. Las pruebas cubren agotamiento, identificadores que solo difieren en bits altos o bajos, reutilización y vida del objeto. En 25 pares en M3 Pro frente a 4f95405, la mediana de `semaphores` pasó de 12.421 a 10.327 µs y la de `semaphores-sparse` de 13.467 a 11.240 µs.

`BLACK_DISPLAY_MODE=3040x1904@165` anuncia un único modo al invitado en Win32, GDI y DXGI. Sin esta variable se mantienen 1920 × 1080 a 60 Hz. El modo es local al proceso de Black y no configura el panel. Para comprobar el tamaño real que pidió el juego, revisar el registro de la cadena de presentación DXGI. La prueba `adapter` contrasta las dimensiones y la frecuencia devueltas por las distintas interfaces. El lanzador exige un ancho de 320 a 4096, una altura de 200 a 4096 y de 24 a 360 Hz.

`BLACK_RENDER_SCALE` multiplica ambos ejes del modo virtual y redondea al píxel más cercano, sin cambiar los Hz. Por ejemplo, `BLACK_DISPLAY_MODE=2560x1440@165 BLACK_RENDER_SCALE=0.75` anuncia 1920 × 1080 a 165 Hz. El tamaño resultante debe respetar los mismos límites. Los juegos que eligen una resolución explícita conservan esa resolución.

### Integración de parches en lote

`tools/check-staged --patch A.patch --patch B.patch --keep --display --replay --cache-deps --cache-pe-incremental --legion-apk` parte del índice preparado y aplica los parches en orden en un índice temporal. Usar solo código revisado, ya que las pruebas ejecutan herramientas de ese árbol. Se registran el SHA-256 de cada parche, los números de los parches anteriores que tocaron los mismos archivos y el árbol de cada paso. Un conflicto detiene el lote antes de compilar. El índice original y los archivos locales permanecen intactos. La prueba de regresión combina dos cambios dependientes sobre el mismo archivo con una edición local y fuerza un conflicto en la segunda posición.

Una vez aprobado el resultado, incorporar las diferencias del árbol inicial al candidato con `git diff --binary BASE CANDIDATO | git apply --index`, sustituyendo ambos identificadores por los impresos. Verificar que `git write-tree` coincide con `.verified-tree` antes de utilizar el binario. Si el índice original cambió, volver a validar la combinación.

El lote de gráficos añade copias de subrecursos completos entre texturas distintas de color y cajas completas explícitas a CopyTextureRegion. La prueba `miparray12-copy` verifica capas y niveles. La referencia de comportamiento es [VKD3D-Proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/command.c#L10264-L10396). Para las constantes inmediatas, los bucles DXBC y los filtros de comparación D32S8 se consultaron [el decodificador de DXVK](https://github.com/doitsujin/dxvk/blob/v2.6.2/src/dxbc/dxbc_decoder.cpp) y [los filtros D3D11](https://github.com/doitsujin/dxvk/blob/v2.7.1/src/d3d11/d3d11_sampler.cpp). Black emite SPIR-V y órdenes Vulkan directamente. La prueba `raw12-lod` usa cuatro niveles solicitados mediante SampleLevel y verifica los extremos del rango de mipmaps.

## Comparación de capturas en desarrollo

Para probar un parche de shaders antes de compilar todo, ejecutar `tools/check-staged --patch CAMBIO --compare-captures DIRECTORIO --captures-only`. Se pueden repetir las opciones de parche y de directorio. Cada directorio privado debe contener capturas `.dxbc` o `.pair` identificadas por su SHA-256. La prueba compara el conjunto aceptado por HEAD con el del índice más los parches. Rechaza cada pérdida individual incluso si el total aumenta. Un resultado parcial conserva los casos pendientes. El modo rápido termina sin publicar artefactos. En la validación completa, omitir `--captures-only` y mantener `--replay` para exigir el éxito de todo el conjunto de regresión.

El primer lote a141acb validó 563 de 697 shaders adicionales de Castlevania frente a 480 en d5fd44b. Los 480 anteriores siguieron pasando. El par pendiente de Ghost falló en ambas versiones. Los 20 shaders D3D11 y 43 pares D3D12 de regresión pasaron. Estas cifras describen traducción y validación SPIR-V. La salida de píxeles y los controles requieren pruebas separadas.

## CPU y audio

La referencia para las lecturas rápidas fue [MemoryOps.cpp de FEX](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/JIT/MemoryOps.cpp). El emisor ARM64 de Black conserva dos intervalos libres de solapamientos. Si el acceso comienza en los últimos quince bytes, se valida el ancho real. Las pruebas `packed-load` y `packed-load-sparse` ejecutan MOVUPS, MOVAPS y MULPS y comprueban el resultado antes de comparar tiempos.

Se consultaron el [período de audio compartido de Wine](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/mmdevapi/client.c#L141-L163) y las [esperas por dirección de FEX](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/Source/Windows/Common/WinAPI/Sync.cpp#L16-L95). El consumidor de Black sigue atendiendo cada solicitud de audio nativo. Los avisos al productor siguen un período de 10 ms, con aviso anticipado cuando cabe un paquete grande o queda poco audio en cola.

En Mac, siete pares alternados con ocho voces y PCM sintético redujeron la mediana de CPU de la máquina virtual de 62,03 a 55,78 ms por segundo. Las catorce ejecuciones conservaron audio continuo. Este ensayo aisló los cambios de sincronización y audio.

## Vistas de memoria y operaciones frecuentes

Black comparte entre la CPU anfitriona y el emisor ARM64 un índice ordenado por dirección inicial. La referencia fue la [búsqueda de vistas de Wine](https://github.com/wine-mirror/wine/blob/master/dlls/ntdll/unix/virtual.c#L1049-L1062). Una edición de regiones descarta el índice. Para vistas solapadas y consultas de longitud cero se conserva la prioridad de la lista original. La prueba contrasta los resultados con una búsqueda lineal tras insertar, modificar, reordenar y retirar vistas.

La microprueba `lock-views` crea 300 regiones, coloca los bloqueos en la última y verifica 180.000 incrementos. En 19 pares alternados sobre M3 Pro con el mismo compilador y 3aef191 de base, el índice aislado redujo la mediana de 274.547 a 62.690 µs. Los dos controles de semáforos tardaron 0,78 % y 1,39 % más. El filtro PCM de una región tardó 2,31 % más y el de regiones separadas 0,49 % menos. Son tiempos de ejecución de programas x64 sintéticos.

Las pruebas `ring-update`, `ring-update-main` y `ring-update-split` comprueban la actualización enmascarada de un índice y devuelven 0x5ad69f0. El emisor reconoce la secuencia completa y conserva la traducción de cada instrucción cuando debe comprobar permisos o fallos. Se revisaron el [despachador de operaciones de FEX](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher.h) y el código ARM64 de la misma revisión.

El registro de transferencias de D3D12 separa las primeras cargas de texturas, las actualizaciones y los reenvíos de la misma versión. `tools/frame-stats` informa tiempos de CPU por cuadro y volumen por categoría cuando coinciden los intervalos de presentación y geometría. Si falta el reloj de CPU, conserva los volúmenes. Las duraciones de envío no representan tiempo de GPU.

## Enlace de shaders

Las pruebas `raw12-struct` y `raw12-void` ejercitan la lectura de búferes estructurados, índices fuera de rango y etapas de píxel sin salidas. Una etapa sin salida de color requiere desactivar la máscara de escritura. El enlace de un par de shaders capturado no comprueba todos los estados de la canalización ni la presentación del juego.

En las comparaciones de 5784137 contra 3aef191 sobre M3 Pro, 17 pares por caso tras dos rondas de calentamiento, las tres variantes de índices circulares redujeron la mediana entre 38,56 % y 55,09 %. El filtro PCM con datos separados tardó 3,27 % menos y el de memoria principal 16,39 % menos. La prueba de bloqueos en 300 vistas pasó de 280.258 a 66.020 µs. Los resultados y los despachos se conservaron en las diez comparaciones. En la verificación aislada pasaron los 311 ejecutables de prueba.

Para D3D11, `mrt11` valida varias salidas simultáneas con vistas fuera de la cadena de presentación. Las vistas de color deben ser contiguas y compartir las opciones de mezcla y la máscara de escritura. El ensayo `stereo-write` comprueba dos escrituras escalares adyacentes de la ruta de audio. Para las dos familias se exige el mismo resultado con memoria principal y vistas separadas cuando corresponda.

En a7793fd la comparación con 5784137 cubrió 21 pares por microprueba en M3 Pro. La mediana de `stereo-write` bajó de 4.286 a 3.915 µs y la de `stereo-write-sparse` de 4.466 a 3.956 µs. Las siete pruebas de control oscilaron entre −0,50 % y +1,05 %. La traducción de las capturas D3D11 avanzó de 586 a 654 de 697, sin pérdidas. El nuevo par D3D12 con interpolación constante enlazó y pasó a la batería privada. Son pruebas de traducción y micropruebas de CPU.

Las sondas de shader llaman a `write` en `probes/validate_shaders.rs`. Al ejecutar `tools/check-shaders`, cada emisión pasa directamente por el validador Vulkan 1.0 del NDK. El validador recibe exactamente los nombres escritos en esa ejecución, sin una segunda lista compartida entre parches ni búsquedas de archivos residuales. La comparación de tiempos sigue ejecutando `check` sin argumentos.

Con la medición de hilos habilitada, `tools/frame-stats --jit` resume motivos de salida de bloques nativos sobre ventanas completas. El muestreo usa distancias aleatorias entre 1 y 2.048 despachos al anfitrión. Los despachos que no ejecutan bloques nativos consumen su posición sin producir muestras. Cada ventana conserva todos los contadores por motivo y hasta cuatro sitios destacados. El recuento agregado por sitio es un mínimo. Las muestras de salida, las de bloques y el tiempo por hilo tienen denominadores distintos.

## Reutilización de compilaciones en la Mac

`tools/check-staged --cache-registry` es una opción para equipos APFS con caché local privada y código de confianza. Incluye bibliotecas del registro, macros de procedimiento y scripts de compilación ya verificados. La identidad usa el manifiesto y Cargo.lock. Se verifican permisos y SHA-256 y se clona en un directorio nuevo. Cargo vuelve a evaluar las huellas. Se excluyen Black, los productos nativos de Black y ring, que emite una ruta absoluta. Si el sistema de archivos o la verificación fallan, se compila desde cero. `--cache-deps` sigue disponible para reutilizar únicamente el decodificador y su cadena mínima.

Si la suma de verificación de una caché privada no coincide, el verificador recompila desde las fuentes. Sólo después de que pasen las pruebas y se confirme el índice, aparta la caché dañada en `.local/.stale-cargo-*` y publica la reconstruida. Una publicación concurrente con otra identidad se conserva.

En una comparación secuencial sobre el mismo árbol y 347 PE ya compilados, el ciclo completo con pantalla, repeticiones, APK y CLI pasó de 153,54 a 132,38 segundos. Ambas ejecuciones pasaron las 317 sondas, 133 pruebas de herramientas, 586 pruebas del núcleo, 673 de laboratorio y las dos pruebas de pantalla. El tiempo depende de la carga compartida del equipo.

Las pruebas `ring-interleaved`, `ring-preload` y `ring-stream` combinan índices circulares con instrucciones SSE. La variante `-main` usa la imagen principal, la normal usa una vista y `-split` separa la máscara. En 19 pares de los dos primeros patrones, 1938226 contra a7793fd, la mediana bajó entre un 25,02 % y un 56,22 %. La prueba mixta detectó una regresión al alternar vistas. Se mide aparte porque las cargas indexadas pueden expulsar la máscara de la segunda vista.

La comparación de e9ef3d0 con 1938226 en M3 Pro, 19 pares por caso, redujo la mediana de `ring-stream-split` un 47,86 % y la de `pcm-filter-split` un 5,72 %. Las otras doce pruebas oscilaron entre −2,25 % y +0,62 %. Los resultados corresponden a instrucciones sintéticas y no miden la velocidad del juego.

En la prueba de Hades II en la Legion el 75,71 % de las salidas nativas muestreadas en Érebo fueron colisiones. Como referencia para el despacho se consultaron [BranchOps.cpp](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/JIT/BranchOps.cpp) y la tabla de búsqueda de FEX. Black reserva un segundo banco de 4.096 entradas para destinos desplazados. La clave mantiene la dirección completa y cada banco registra por separado las posiciones que debe invalidar. El coste adicional es de aproximadamente 64 KiB por VM.

### Comparación de estados de D3D12

Usar `tools/check-staged --patch CAMBIO --compare-pso REGISTRO --captures-only` con una o más trazas locales de `compat pso12-v1` a `v4`. Se puede combinar con `--compare-captures` y omitir `--captures-only` para continuar con la compilación completa. Se extraen únicamente las filas de estados a una copia temporal. El mismo lector agrupa las filas en ambas versiones del validador. Cada grupo devuelve los números de registro que lo forman, empezando en 1 en el orden de los archivos especificados. Una pérdida individual, un informe parcial o una versión desconocida impiden publicar el lote.

En la traza de Ghost con 115 solicitudes y 75 estados distintos, 7c4e9a4 acepta 110 solicitudes correspondientes a 70 estados. Reducir el límite a cinco salidas en un parche de prueba produjo ocho pérdidas identificadas por número de registro. Esta comprobación se limita al estado fijo. La creación del pipeline completo también requiere que los shaders y sus recursos sean compatibles.

Con 7c4e9a4, las medianas de 17 pares de pruebas de escritura de vectores en la Mac bajaron entre 15,25 % y 33,67 % frente a e9ef3d0. La sonda de bloqueos `lock-views` tardó 3,82 % más y al repetir con 43 pares tardó 3,68 % más. Se mantiene en las comparaciones del traductor.

### Muestras de CPU y geometría en 6cf6523

En la M3 Pro, la mediana de tiempo de `longjump-repeat` bajó 31,73 % de e94dbd5 a a7fb27f con un 74,99 % menos de retornos al anfitrión. Entre 1100594 y 0fb43ce las tres sondas de filtros PCM mejoraron entre 5,28 % y 6,98 % en 25 pares. Son pruebas de componentes. La comparación de `indexed` entre 0fb43ce y 6cf6523 pasó de 20.250 a 20.298 µs en 43 pares, una variación del 0,24 %.

`geometry11` alterna índices y vértices, sobrescribe datos tras grabar los dibujos y recicla tres cuartos de los identificadores. Antes se detenía al pedir el identificador 513. Con 2.048 y en una segunda compilación con `-DBLACK_GEOMETRY_BUFFERS=8192`, devolvió 0x2000 en Vulkan directo y por pantalla. Las cuatro lecturas sumaron 32.768 bytes por ejecución remota. Se mantiene el presupuesto de 256 MiB y un máximo de 768 asignaciones. Se retienen las porciones en uso hasta completar el lote. Referencias de diseño para agrupar los recursos en memoria compartida en [Khronos](https://docs.vulkan.org/guide/latest/memory_allocation.html) y [DXVK](https://github.com/doitsujin/dxvk/blob/master/src/dxvk/dxvk_memory.cpp).

Al añadir lecturas estructuradas de vértices se aceptaron 692 de 697 capturas D3D11 frente a 689 en 0fb43ce. Los tres pares DXIL de diagnóstico validaron con el nuevo soporte para firmas ausentes y parámetros vacíos. Las 115 solicitudes de estado fijo de la traza de Ghost conservaron las 110 aceptadas. El resultado mide la traducción de cada entrada por separado.

### Enlaces y pruebas de GPU en b19ab29

En la M3 Pro, la mediana de `device-poll` bajó 14,88 % al conservar enlaces para enumeraciones de dispositivos y lecturas de archivos en 790ea93. En esa revisión apareció una regresión en `lock-views`. Con la ruta de sincronización de 07d1af2 se redujo de 72.635 a 34.635 µs en 37 pares. La mediana respecto de 9c9c049 fue 45,83 % menor en 25 pares. Las pruebas de memoria ejecutable, contención y cambio de hilo se mantienen. Ver [enumeración de dispositivos en Wine](https://github.com/wine-mirror/wine/blob/master/dlls/setupapi/devinst.c) y [sincronización en NTDLL](https://github.com/wine-mirror/wine/blob/master/dlls/ntdll/sync.c).

La reserva de enlaces de b19ab29 se asigna bajo presión y consume 1 MiB cuando se activa. La métrica `host` cuenta retornos al bucle de la VM. Una colisión resuelta en Rust dentro del despachador nativo no incrementa ese contador. En 21 pares frente a 07d1af2, las tres sondas cortas de bloques mixtos de 4.616, 7.952 y 12.008 destinos redujeron los retornos entre 37,47 % y 58,66 %, con variaciones de tiempo entre −3,18 % y +1,01 %. Las comparaciones de rendimiento deben incluir tiempo de CPU y de pared. La cobertura de la caché por sí sola no mide el coste de ejecución.

La compilación de sondas usa cabeceras independientes para D3D11, D3D12 y DXIL. Cambiar un shader exclusivo de D3D11 ya no obliga a reconstruir todas las pruebas D3D12. La caché incremental sigue ejecutando las sondas aunque se reutilice el PE.

En b19ab29 pasaron 371 sondas de Mac. El conjunto D3D11 llegó a 695 de 697 capturas. Validaron los 45 pares D3D12 y los cuatro pares de diagnóstico, incluido el que usa tablas del módulo DXIL. La prueba `table66` compara el dibujo por pantalla y la prueba `csheap12-scalar` comprueba escrituras R32_FLOAT con una vista compatible. La variante `-mismatch` comprueba el rechazo de una vista incompatible. Son controles de traducción y píxeles, independientes de la ejecución de Ghost.

### Adaptación por familias en 2618dca

La primera ronda combina las búsquedas de grupos, índices de hilos, ramas sin retrocesos, muestreo, tablas de recursos estáticas y kernels sin cuerpo de DXIL, con las mejoras de clasificación de bytes, consultas de texto e importaciones. Pasaron 381 sondas PE en Mac. Las dos variantes estáticas de RGBA y la de R32_FLOAT con espacios de registros verifican 10.240 píxeles por ejecución y cinco lecturas de vuelta en el receptor. Las capturas reales de diagnóstico D3D12 pasaron de 3 a 4 aceptadas entre 29, los pares de diagnóstico conservaron 4 de 5 y los 45 pares de reproducción siguieron pasando.

Las referencias de la CRT son [locale.c de Wine en Proton](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/msvcrt/locale.c) y [las exportaciones de UCRT](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ucrtbase/ucrtbase.spec). Black deriva las máscaras de la configuración C para 256 bytes y EOF. Se mantienen los resultados booleanos de los clasificadores de Black y el bit 0x100 para letras en la tabla de `__pctype_func`. La sonda `ctype-masks` verifica 131.584 combinaciones de argumento y máscara de `_isctype` además de los cambios de mayúsculas. Las llamadas a `GetCurrentThreadId` y a operaciones de sincronización conservan las rutas de traza, redirección y despertar.

El contador `full` de enlaces cuenta vaciados de al menos un banco completo. En 55c686f se amplió el registro de escrituras dispersas de 128 a 1.024 por banco. En 2618dca una sucesión de 2.048 colisiones secundarias también puede habilitar la reserva, incluso con pocos destinos distintos. Para comparar revisiones usar las distribuciones de tiempo además del número de vaciados.

`tools/check-fex-lanes --fex RUTA_FEX --black target/mac/release/black --min-passed 212` usa los vectores declarativos de [SSELanePreservation](https://github.com/FEX-Emu/FEX/tree/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/unittests/ASM/SSELanePreservation). Construye sondas propias con plantillas de operandos admitidas. No arranca FEX. Con 2618dca se validaron 176 de 231 casos, con 30 instrucciones no admitidas, 25 omisiones y ninguna discrepancia en los resultados comparados. Las operaciones horizontales, las cargas parciales y las mezclas de registros elevaron el resultado a 206 casos y 3.036 palabras de 64 bits verificadas. La ampliación del lector permite probar los 231 casos. En la primera ejecución completa, 212 coincidieron con 3.224 palabras verificadas y 19 se detuvieron por operaciones pendientes. Usar `--strict` para exigir el corpus completo.

### Comparación del compilador de Proton

El compilador [dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/tree/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c) se prueba como biblioteca independiente con la API C. Está en los [submódulos de vkd3d-proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/master/.gitmodules). Usar una copia local de confianza en esa revisión con sus submódulos inicializados.

```sh
src=/ruta/al/dxil-spirv
build="$PWD/.local/dxil-reference-mac"
cmake -S "$src" -B "$build" -G Ninja -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_BUILD_TYPE=Release
cmake --build "$build" --target dxil-spirv-c-shared -j4
tools/compare-dxil "$src" "$build"
```

Con las 29 muestras DXIL de diagnóstico de Ghost disponibles después de 98bc81f se validaron 29 módulos de referencia y 4 de Black en 2618dca. Ambos pasan por `spirv-val` para Vulkan 1.3 y Black conserva su validación Vulkan 1.0. La referencia usa conjuntos sintéticos por clase de descriptor, contempla contadores de UAV y presupone alineación de cuatro bytes para SSBO. Un módulo válido puede necesitar características o recursos ausentes en una GPU. Esta prueba no comprueba las firmas de raíz del juego, el enlace de etapas ni la equivalencia visual.

`tools/check-staged --compare-captures .local/diagnostics12 --captures-only` compara las identidades individuales de los archivos DXIL y los pares entre HEAD y el índice. Las entradas aún rechazadas pueden permanecer en el directorio. El control falla si se pierde un caso admitido, incluso con un aumento neto del total. Para obtener más de un cómputo por tipo de recursos, `BLACK_TEST_CS_ONLY=1 BLACK_TEST_SHADER_BATCH=1` limita las muestras DXIL a cómputo. Los casos con máscara cero y 0x06000000 conservan hasta cuatro programas distintos por máscara. El límite de la tanda se mantiene en 16 programas y 256 KiB.

Cuando hay archivos DXIL, `--compare-captures` compara también el perfil experimental de HEAD con el mismo perfil del índice. Este perfil activa `guarded-dxil`, `wave-dxil`, `typed-dxil` y `ssbo-dxil`. Una pérdida en cualquiera de los dos perfiles detiene el lote. El registro identifica por hash cada módulo ganado y distingue los cambios de diagnóstico en módulos que siguen rechazados.

Para contrastar los dos perfiles con la referencia externa, agregar `--compare-dxil "$src" "$build" .local/diagnostics12` a `tools/check-staged`. Usa la biblioteca local de confianza y las entradas privadas. El informe `dxil.log` del directorio verificado separa los resultados por identidad de módulo. Agrupa los rechazos de Black donde la referencia produjo SPIR-V válido. La pérdida de un caso aceptado por la compilación predeterminada detiene el lote incluso si aumenta el total. El ensayo sólo compila y valida módulos.

```sh
tools/compare-dxil "$src" "$build" --experimental
tools/check-embedded-shaders --experimental12
```

Para separar presentación y espera de GPU en la Lenovo, usar `tools/compare-frames --swap --baseline RUTA/lab.log INICIO:FIN`. Requiere un `display.log` adyacente de una sesión D3D12 terminada con los registros `BlackLab` y `BlackScreen`. El número de cuadros del invitado debe coincidir con los envíos y las confirmaciones de pantalla. El desglose usa sólo los lotes íntegros dentro del intervalo, indicados por `swap_frames`. Las métricas de geometría, CPU y cadencia mantienen la ventana original.

`swap_feedback_ms_frame` mide la espera de respuesta del presentador, que puede corresponder al cuadro anterior. `swap_complete_ms_frame` incluye la espera restante del fence y la liberación de recursos. Ambas pueden solaparse con trabajo de otros hilos, por lo que no se deben sumar al tiempo de cuadro.

### Bucles locales y control de regresiones SIMD

Como referencia para evitar consultas de destino repetidas se revisó [BranchOps.cpp de FEX](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/JIT/BranchOps.cpp#L96-L100). Black emite un salto ARM64 directo cuando el destino coincide con el inicio del mismo bloque. Se comprueba el presupuesto en cada vuelta. Las escrituras en código ejecutable conservan la salida para invalidación. La traza y la ejecución sin enlaces mantienen una vuelta por entrada.

En M3 Pro con 31 pares alternados frente a 0b29aec, la mediana de `scalar-chain-staggered` bajó de 6.909 a 5.405 µs. En los otros ocho ensayos el cambio estuvo entre −0,99 % y +1,02 %. La prueba mide CPU aislada.

`tools/check-staged --compare-lanes RUTA_FEX BLACK_ANTERIOR` exige las 231 pruebas de conservación de registros, las 14 de permutaciones y las 96 de cargas dispersas. Para las primeras, si el candidato rechaza una operación, el mismo PE se prueba con una compilación anterior de confianza para identificar regresiones. Un fallo, una omisión o una discrepancia impide conservar la compilación como verificada.

`tools/check-staged --wine-paths RUTA_PATH_C RUTA_ENVIRON_C` añade 235 casos de rutas y expansión de variables. Los dos argumentos apuntan a [kernelbase/tests/path.c](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/tests/path.c) y [kernel32/tests/environ.c](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernel32/tests/environ.c). Los lectores comprueban los hashes de las tablas de Wine, las permutaciones y las cargas dispersas antes de generar sus PE temporales. Ambas opciones se pueden combinar.

`tools/check-staged --dxil-probes --display` ejecuta también `check-dxil-grid`, `check-dxil-quad` y `check-dxil-scatter` en paralelo una vez construido el ejecutable de laboratorio. Se pueden configurar `DXC` y `SPIRV_VAL` con rutas absolutas. La opción de pantalla añade la presentación en un segundo proceso a la prueba de escritura indirecta. Estas comprobaciones funcionan sin tablet.

### Derivadas de píxel en DXIL

La traducción de las operaciones 83 a 86 sigue el [mapeo de dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/opcodes_dxil_builtins.cpp#L227-L230). Black conserva la distinción entre derivadas finas y gruesas, activa DerivativeControl y las acepta sólo en el bloque de entrada del shader de píxel antes de cualquier descarte. Los cinco pares de diagnóstico de Ghost pasan la validación de SPIR-V tras enlazar las etapas en Mac. Falta verificar su imagen en el dispositivo.

### Arreglos de profundidad D3D12

Para las vistas de profundidad se revisaron las rutas de [recursos](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353e/libs/vkd3d/resource.c#L8229) y [comandos](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353e/libs/vkd3d/command.c#L4468). Black comprueba el soporte de D32_FLOAT de Vulkan antes de crear un arreglo de un nivel y una muestra. Se pueden limpiar rangos, dibujar en una capa y copiar subrecursos completos. Quedan fuera los dibujos simultáneos sobre varias capas y las copias parciales.

`deptharray12-place` reproduce la reserva de 128 MiB. Las pruebas `deptharray12` y `deptharray12-transfer` comprueban 32.768 valores cada una con ocho capas. Las variantes negativas comprueban el rango de la vista, el nivel, la capa de origen y el formato de la copia.

`deptharray12-rewrite` escribe dos versiones de cada capa fuente en un mismo lote. Se reservan espacios independientes hasta ejecutar sus copias. La pantalla separada recibe ocho cargas y devuelve ocho lecturas con 131.072 bytes por sentido. Se verifican los 32.768 valores y los 4.096 píxeles de presentación.

### Espera cooperativa de Present en Direct3D 12

La referencia de [vkd3d-proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353e/libs/vkd3d/swapchain.c#L1054-L1119) separa la solicitud de presentación del control de latencia. Con `BLACK_LAB_COOPERATIVE12=1` en `tools/mac-lab` o en una prueba de pantalla de `tools/steam-test`, Black mantiene una presentación en vuelo y suspende al hilo invitado que la pidió. Los demás hilos pueden ejecutar trabajo y atender el audio. Si están todos esperando, el planificador espera datos del visor o el siguiente temporizador. El contador de presentación, el índice del búfer y la entrada cambian juntos al recibir la confirmación autenticada. Las lecturas de GPU o las esperas previas de una valla mantienen la ruta síncrona. La opción está desactivada por defecto.

`tools/check-display12` comprueba 1.799 presentaciones diferidas en 1.800 solicitudes de `present12`. El primer cuadro ya esperó su valla. También compara los píxeles con y sin mando, en lotes partidos y tras leer capas de profundidad. Con estadísticas habilitadas, `publish_us` en un cuadro diferido mide el envío. `compat cooperative12` informa el número de envíos diferidos, consultas y la suma `ack_us` de tiempo hasta recibir respuesta. Esa suma puede incluir ejecución invitada. Para una comparación de fluidez se usan ventanas equivalentes de tiempo de pared y el contador de audio faltante.

Para comparar un intervalo delimitado de la partida con una repetición, indicar el primer cuadro de la misma acción y usar `tools/compare-frames --baseline anterior.log 11497:12054 --candidate nuevo.log 11712:auto`. Se elige el final más próximo a la duración de referencia entre ventanas consecutivas completas. La repetición debe cubrir toda esa duración sin pulsar otro botón. Las estadísticas de geometría y tráfico se agrupan al enviar el cuadro diferido. El tiempo de confirmación corresponde a las respuestas recibidas hasta ese envío. Las transferencias sólo se comparan si coinciden todos los límites del intervalo. El ahorro por filas es la parte del contenido que ya estaba en el receptor, medido antes del cifrado.

### Diagnóstico dirigido

Durante la captura por lotes, `BLACK_TEST_CS_MASK12=0x4000` selecciona los contenedores DXIL de cómputo cuya máscara SFI0 coincide exactamente. Requiere `BLACK_TEST_SHADER_BATCH=1` sin pantalla. El receptor vuelve a comprobar la etapa, la máscara y la suma de cada contenedor antes de guardarlo. El límite total sigue siendo 16 muestras y 256 KiB. Sin filtro se conserva el muestreo por familias. Los archivos permanecen en `.local/diagnostics12/`.

En una Mac ARM64 con MoltenVK y un solo heap de memoria, `tools/check-memory11` inyecta fallos de reserva de imágenes D3D11 durante la grabación y después del envío. Se comprueba que el reintento preserve 16.384 píxeles y los recursos pendientes. La prueba adicional con tres heaps simulados verifica la identidad de las cuatro imágenes que pertenecen a los otros dos. Una denegación por presupuesto, un error de enlace o un fallo sin caché recuperable no debe activar el reintento.

### Dependencias de las sondas PE

En el árbol 9ab63d2, la aparición de una cabecera local desencadenó 500 compilaciones y la fase PE tardó 261,59 s. La caché incremental ahora sigue también las inclusiones transitivas de `probes/`, incluso las ramas condicionales y rutas con el mismo nombre de archivo. Los nombres generados bajo `target/` siguen contando para las órdenes con `-I` porque pueden ocultar cabeceras del sistema. Una dependencia real no prevista por el análisis impide guardar el ejecutable. Se siguen ejecutando todas las sondas.

### Constantes de ARM64

La referencia de FEX es [LoadConstant en Arm64Emitter.cpp](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/ArchHelpers/Arm64Emitter.cpp#L421-L515). El emisor de Black omite fragmentos nulos de 16 bits, usa MOVN para los patrones de extensión con unos y reconoce máscaras circulares con un único tramo de bits encendidos. La prueba `compact_constants_execute_with_full_register_width` comprueba longitud de código y valor de 64 bits ejecutando cada caso en ARM64.

### Integración de CPU y pantalla

Cuando dos parches tocan el mismo archivo Rust, `tools/check-staged` adelanta las tres verificaciones de Clippy en paralelo antes de iniciar la compilación de ejecutables y del APK. Se ejecuta cada una una sola vez. El caso que motivó el cambio fue una prueba de UAV que conservaba la firma anterior tras unir dos parches. El lote fallido tardó 192 s, incluidos 181,55 s de compilación PE.

En la ruta cooperativa de D3D12, tras consultar sin éxito la confirmación de una presentación, el planificador espera hasta 64 µs antes de volver a consultar mientras siga habiendo otros hilos listos. La espera bloqueante, el despertar del descriptor, un fence ya completado y la siguiente presentación evitan esta restricción. No se añade ninguna suspensión al hilo emulador. `tools/compare-frames` compara consultas por cuadro, porcentaje diferido y demora de confirmación por presentación diferida solo si coinciden todas las ventanas.

La sonda `relative-lookup` recorre tablas de desplazamientos con lectura dinámica y control de rango. La mediana de 54 pares en la Mac mejoró un 13,22 % con índices mixtos, un 7,50 % en memoria dispersa y un 4,47 % con destino fijo. Se preservaron las secuencias de ARM64 de los seis controles y se contrastaron 62 ejecutables en tres modos, con ocho ejecuciones por modo. Las sondas de CPU no predicen la ganancia en la partida.

### WinHTTP sin conexión

La sonda `winhttp.exe` crea una sesión síncrona, una conexión y una solicitud. Comprueba el cierre de identificadores, las opciones, los plazos y la ruta de error al enviar. El resultado esperado es `0x48545450`. Los envíos fallan con `ERROR_WINHTTP_CANNOT_CONNECT` (12029) sin abrir una conexión de red. El soporte actual excluye proxies explícitos, sesiones asíncronas y conexiones WebSocket activas.

El comportamiento de los identificadores y de las solicitudes se contrastó con [WinHTTP de Microsoft](https://learn.microsoft.com/en-us/windows/win32/winhttp/hinternet-handles-in-winhttp) y con [session.c](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/winhttp/session.c) y [request.c](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/winhttp/request.c) de Wine en Proton. El código de Black y la sonda se ejecutan sin cargar Wine.

## Constantes gráficas de Direct3D 11

`uniform-extent11` compara 55 imágenes de 64 × 64 en el mismo proceso y en el receptor de `tools/check-display11`. La sonda x64 también cambia de shader después de actualizar el mismo búfer sin esperar a la GPU. El rojo del primer dibujo, el azul del segundo y los cuatro componentes cero del tercero deben coexistir en el mismo destino.

El [rango visible por el shader](https://learn.microsoft.com/en-us/windows/win32/api/d3d11_1/nf-d3d11_1-id3d11devicecontext1-pssetconstantbuffers1) puede exceder la memoria del recurso. Black conserva el tamaño lógico y amplía el almacenamiento de Vulkan sólo si es necesario. Los datos iniciales ausentes se tratan como ceros por decisión local, siguiendo el [inicializador de DXVK](https://github.com/doitsujin/dxvk/blob/f90f1bf180f41356695ddf3df6af62119fb64a3e/src/d3d11/d3d11_initializer.cpp#L106-L143). El ensayo también comprueba que [leer constantes sin búfer](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm) devuelve ceros. Las etapas gráficas comparten un solo búfer interno de 64 KiB, creado en el primer uso de una ranura vacía. Las condiciones del cómputo se conservan.

## Comparaciones por pares y cortes de audio

`tools/compare-probes --paired` compara los tiempos de cada par alternando cuál se ejecuta primero. Conserva las comprobaciones de resultado, instrucciones e importaciones y descarta las rondas de calentamiento. `paired_median` mide la mediana de los cambios porcentuales de tiempo. `paired_mad_pp` es su desviación absoluta mediana en puntos porcentuales. `faster` y `tied` cuentan victorias y empates del candidato.

En la M3 Pro, con binarios release de `02ef1b9` y `da6b014`, dos calentamientos y 15 pares por PE, los ocho casos que ejercitan las optimizaciones mejoraron en todos los pares. Los valores son tiempos de ejecución de las sondas x64, sin conversión a FPS de una partida.

| Sonda | Cambio por pares | Desviación absoluta mediana en puntos |
| --- | ---: | ---: |
| signed-index-main | −24,75 % | 3,02 |
| signed-index-extend | −32,09 % | 2,32 |
| signed-index-random | −19,33 % | 1,24 |
| signed-index-control | −0,29 % | 4,42 |
| step-compare-index | −32,97 % | 2,41 |
| step-compare-direct | −36,70 % | 1,93 |
| step-compare-body | −19,90 % | 0,80 |
| step-compare-sparse | −29,23 % | 5,48 |
| step-compare-control | +1,81 % | 3,70 |
| constant11 | +0,07 % | 0,84 |
| structured11 | +0,33 % | 1,08 |

`tools/compare-frames` indica cuántos cortes comenzaron en el intervalo y separa las tramas sustituidas por silencio según el estado del aviso y la reserva del búfer. `neither` indica que no había ninguno pendiente, `request` sólo el aviso, `held` sólo la reserva y `both` ambos. Estos estados son observaciones del callback. Si los contadores se leyeron en medio de una actualización y las sumas difieren, `audio_detail_valid=0` conserva el total y omite el desglose. El máximo de duración acumulado desde el inicio de la sesión no permite determinar el máximo de un intervalo.

## Búsquedas de bordes con límites interpolados

`edge-walk11` prueba en la Mac un shader de píxel de Direct3D 11 que recorre cuatro direcciones. Cada canal devuelve la posición final de una búsqueda. Se comparan 12.288 píxeles con un cálculo entero independiente. La segunda imagen incluye recorridos de más de 128 pasos y la tercera usa un desplazamiento nulo.

El traductor reconoce un límite interpolado, dos pruebas sobre la muestra y una actualización de un eje con un paso constante durante la búsqueda. Preserva el [bucle de Shader Model 4](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/loop--sm4---asm-) con la condición original. Si el avance redondeado deja la coordenada igual, volver a muestrear con nivel explícito repetiría el mismo resultado. El traductor detecta ese caso en el siguiente encabezado. No presupone un número de pasos por píxel. Los casos con derivadas implícitas, cambios en los dos ejes o registros incompatibles siguen rechazados.

En la M3 Pro se enlazaron también tres variantes de vértices y dos de píxel capturadas. Con entradas sintéticas uniformes sin bordes y con cada orientación por separado, las seis combinaciones dieron los valores esperados en 18 lecturas de 64 × 64 por modo. Las imágenes completas de la escena requieren una prueba de juego.

## Rendimiento de CPU y comprobaciones gráficas en 2a6c1ee

En la Mac M3 Pro, el control completo de 2a6c1ee pasó 499 ejecutables x64, las dos pruebas de presentación y los 231 casos de comparación con FEX. Se compilaron el ejecutable y el APK para Android sin instalarlos. Para comparar los binarios de macOS de da6b014 y 2a6c1ee, usar la carpeta de PE de la segunda compilación y dos rutas absolutas en `BASE` y `ACTUAL`.

```sh
tools/compare-probes --baseline "$BASE" --current "$ACTUAL" --paired --samples 31 --warmup 4 \
  target/scalar-zeros-*.exe target/step-chain-*.exe target/pcm-filter-split.exe \
  target/import-static.exe target/import-section.exe target/import-dynamic.exe
```

El cambio es la mediana de las variaciones de tiempo dentro de cada par. El orden de ejecución alterna. Se exige el mismo retorno y los mismos contadores de instrucciones e importaciones.

| Trabajo | Cambio de tiempo |
| --- | ---: |
| Operaciones escalares SSE entre registros, cuatro casos | −14,73 % a −8,74 % |
| INC y DEC consecutivos, tres casos | −37,14 % a −32,60 % |
| Importación estática, sección crítica y resolución dinámica | −2,77 %, −5,20 % y −11,70 % |
| Controles de memoria, vectores completos, pasos separados y filtro PCM | −0,06 % a +0,31 % |

En una prueba privada de FMOD 2.02.33 se procesaron señales propias a 48 kHz con reverberación sin salida al dispositivo. Las comparaciones de da6b014 con ef74f44 usaron 24 pares de 512 actualizaciones por carga. Con dos voces se midió −0,45 % y con 32 voces filtradas +1,06 %. Ambos intervalos incluyeron cero. Las ocho comprobaciones de la salida de la mezcla coincidieron. Los resultados de las sondas cortas no permiten estimar FPS ni cortes de audio del juego.

En 15 pares por ejecutable local, hasta la primera solicitud a Steam, el cambio mediano fue +0,03 % en Castlevania, +0,22 % en Hades II y +0,14 % en Ghost. Los recuentos de instrucciones e importaciones coincidieron entre las dos versiones en cada caso. Los tres modos de comparación interna también coincidieron en sus ocho repeticiones. En Ghost esos modos terminan antes, en la primera frontera de hilo de la prueba.

Con las capturas privadas se validaron 697 de 697 módulos D3D11 y 6 de 63 DXIL. El perfil experimental aceptó 9 de los mismos 63 DXIL. Dos módulos que antes fallaban se ejecutaron con datos sintéticos en la GPU de la Mac.

- El shader de píxeles usó un programa de vértices propio, dos texturas y dos destinos RGBA8. Se compararon 8.192 píxeles con una referencia de CPU, con tolerancia de una unidad por canal RGB y alfa exacto. La lectura directa y el receptor separado dieron el resultado esperado.
- El shader de cómputo del perfil experimental usó grupos de 8 × 8, tres entradas y una salida. En seis pasadas de 64 × 8 se comprobaron 12.288 componentes RGBA8 idénticos a la referencia de CPU. Al modificar a propósito el byte esperado número 19, el verificador señaló ese mismo desplazamiento.

Estas pruebas cubren los módulos aislados. Para medir la escena completa quedan pendientes los recursos reales, la sincronización de la presentación y los controles en la Legion.

### Escrituras en DLL y saltos con comparación previa

La tabla de memoria distingue tramos de 64 KiB en las vistas de lectura y escritura de DLL con secciones de código separadas. Como en el [seguimiento por páginas de FEX](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/LookupCache.h#L128-L157), las escrituras solo requieren invalidación si pueden alcanzar código. Black incluye el margen de la página reutilizable de 4 KiB. Conserva el límite de la vista completa cuando hay memoria compartida o posibles colisiones dentro de la vista. En cinco DLL de prueba se evitaron las 20.000 invalidaciones por datos intercalados. El control que cambiaba instrucciones mantuvo las 20.000.

Para un salto por igualdad o desigualdad después de CMP o TEST, el traductor puede consultar el bit Z guardado en x9 si las operaciones intermedias lo preservan. Las pruebas comparan ramas directas y de retorno, lecturas desde dos vistas, fallos y límites de ejecución.

La vía directa para los 64 primeros índices de almacenamiento local por hilo conserva la dirección comprobada de la ranura entre la validación de la importación y el acceso a memoria. Las rutas con redirección, cambios de hilo pendientes, protección de código, índices sin reservar o almacenamiento ampliado siguen pasando por sus controles anteriores. TlsGetValue limpia el último error cuando tiene éxito. TlsGetValue2 lo conserva.

Cuando tres instrucciones POP de 64 bits terminan en RET, el emisor comprueba los 32 bytes de la pila y usa dos cargas de pares. Si hay un solapamiento o solo se puede leer parte de la pila, ejecuta los pasos individuales para conservar la dirección del fallo y los registros ya actualizados. Las sondas `pop-return`, `pop-return-repeat` y `pop-return-sparse` cubren un cuerpo con bifurcación, destinos repetidos y una pila asignada por VirtualAlloc.

### Recursos de módulos PE

FindResource y FindResourceEx comparten con LoadBitmap el recorrido del directorio de recursos. Se admiten tipo y nombre numéricos, cadenas con prefijo # y nombres Unicode. La búsqueda por idioma tiene en cuenta el idioma primario, los recursos neutros y la configuración inglesa de Black. La variante sin idioma puede recurrir a la primera entrada disponible. El identificador de recurso corresponde a la entrada de datos. LoadResource y LockResource permiten leer directamente los bytes de la imagen cargada. Al retirar una DLL se eliminan sus identificadores.

La sonda `gdi` ejercita ambas variantes A y W, dos idiomas, direcciones estables y errores de búsqueda. La prueba Rust `resources_are_scoped_to_their_loaded_module` incluye entradas truncadas, referencias a otro módulo y descarga. Para contrastar las llamadas se consultaron el [cargador de Wine en Proton](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/kernelbase/loader.c#L990-L1073), la [selección de idioma](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/ntdll/resource.c#L180-L229) y la [documentación de FindResourceW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-findresourcew).

### Coste de las llamadas frecuentes

La caché de importaciones identifica las llamadas de d3d12.dll al resolver el nombre. Las llamadas de registro de comandos y las de bloqueo mantienen sus controles propios antes de consultar si hay trabajo pendiente para las funciones de hilos. La ruta de almacenamiento local conserva los controles de reanudación y de escrituras en memoria ejecutable.

En la Mac se compararon 31 pares alternados con 3a3f513, después de tres pares de calentamiento. El tiempo mediano por par bajó un 4,66 % al combinar topología y referencia de stencil, un 6,75 % en la sección crítica y un 4,11 % al consultar y modificar el almacenamiento local. El cambio en la prueba de cuadro fue de −0,09 % y el de filtrado de audio de +0,53 %. Las pruebas comprobaron el resultado, las instrucciones, los despachos y las llamadas de cada ejecución.

### Filtro de máximos y mezcla de audio

En la M3 Pro, el perfil experimental de DXIL pasó de 13 a 14 de las 63 capturas de Ghost. El perfil predeterminado conservó 6. El nuevo caso calcula el máximo de una región por píxel. En seis despachos del shader capturado con datos de prueba se contrastaron 12.288 valores R32_FLOAT con un cálculo independiente en CPU. La mutación de un bit en el resultado esperado produjo un fallo en el índice 2065. También se rechazaron un descriptor de tipo incorrecto y un paso que excedía el límite. Para reproducir el caso sintético se puede usar [la prueba de cuadrícula](dxil-bindings.md).

La primera versión generaba una división y un resto por muestra para reconstruir las coordenadas. Al incrementar las coordenadas directamente, el lote de 384 despachos con salidas de 512 × 256 tardó un 7,83 % menos en la mediana de 29 pares alternados. Con salidas de 64 × 32 bajó un 3,93 % en 25 pares. Las dos versiones se construyeron con la misma configuración de prueba. Los tiempos incluyen la ejecución del programa de prueba, las transferencias y la verificación. Los lotes de seis despachos no mostraron una ventaja clara.

En la traza de Érebo de Hades II, el hilo de mezcla consumió el 30,20 % del tiempo de CPU medido entre los cuadros 7653 y 7961. El ensayo independiente usó la biblioteca FMOD local del juego con audio generado, salida silenciosa, 512 actualizaciones de 1024 tramas estéreo a 48 kHz y dos cargas de 2 y 32 voces. Se verificaron las muestras antes de medir. Se descartaron las variantes de saltos y caché de memoria que no demostraron una mejora repetible con ambas cargas.

### Bucles de audio SSE con paso constante

En `920598e`, Black comprueba por adelantado los accesos de 32 vueltas de un bucle escalar de precisión simple o doble. Mantiene las muestras en registros ARM64 durante 31 vueltas y usa el bloque ordinario en la última para actualizar los indicadores y el salto. Las cargas y escrituras conservan el orden de x86, incluso con búferes solapados. Si una vista no cubre todo el intervalo, la escritura puede modificar código o queda poco presupuesto de ejecución, Black continúa instrucción por instrucción. Las pruebas comparan registros, memoria, indicadores, contador de instrucciones y dirección de fallo.

La [prueba de dos filtros en serie](../probes/scalar-cascade.c) procesa 1.048.576 muestras. El cálculo independiente en C y el PE de Windows devuelven `0x5e3ec4e9`. Se detectaron seis alteraciones que afectan a los componentes superiores de los registros vectoriales, los signos, las escrituras, el contador o los márgenes del búfer.

```sh
tools/build-probe scalar-cascade
cc -std=c11 -DORACLE -ffp-contract=off -O2 probes/scalar-cascade.c -o target/scalar-oracle
target/scalar-oracle
tools/compare-probes --baseline "$antes" --current "$despues" --paired --warmup 3 --samples 51 target/scalar-cascade.exe
```

En la M3 Pro se compararon las compilaciones release de laboratorio de `c1eece2` y `920598e`. Se registró el tiempo de CPU del proceso para el PE, con tres pares de calentamiento y 51 pares medidos en orden alterno. La mediana pasó de 8,632 a 6,186 ms. La mediana de la reducción por par fue del 28,41 %. Los 51 pares mejoraron, con el mismo resultado y 25.330.734 instrucciones traducidas. En los controles `pcm-filter-split`, `mix-sse`, `gated-sse` y `filter-sse` las diferencias medianas por par quedaron entre −0,30 % y +0,58 %.

Con la biblioteca FMOD de Hades II, audio generado y salida silenciosa, se hicieron dos pares de comprobación de muestras y 31 pares de medición por carga. Se cronometraron las 512 actualizaciones después de 16 de calentamiento. Las comprobaciones y las mediciones usaron pasadas separadas para excluir del intervalo el cálculo del hash de las muestras.

| Voces con reverberación | Hash de las muestras en ambas versiones | Tiempo anterior | Tiempo nuevo | Cambio mediano por par | Pares más rápidos |
| --- | --- | ---: | ---: | ---: | ---: |
| 32 con filtro de paso bajo | `3b3e4a2a` | 495,53 ms | 450,37 ms | −8,47 % | 31/31 |
| 2 sin filtro de paso bajo | `53d46f73` | 194,31 ms | 193,96 ms | +0,16 % | 14/31 |

Los tiempos de las dos columnas son medianas independientes. El cambio por par se calcula antes de tomar la mediana. En dos voces no hubo una ventaja repetible. El ensayo no incluye la salida de sonido de Android ni permite estimar los FPS de una partida.

### De textura a búfer en Ghost of Tsushima

El [despacho local con destino R32_FLOAT](dxil-bindings.md#muestreo-hacia-un-búfer-lineal) elevó la cobertura experimental de 14 a 15 de las 63 capturas DXIL de Ghost. Las seis del perfil predeterminado siguen pasando. Se compararon ocho despachos del shader real con datos de prueba contra un cálculo en CPU y una traducción independiente de dxil-spirv en Vulkan. Black reprodujo las 34.816 palabras esperadas en cada una de tres variantes locales, incluidas las posiciones que debían quedar intactas. Se detectaron cuatro alteraciones intencionadas y se rechazaron doce configuraciones inválidas. En `920598e` dos comprobaciones adicionales confirmaron que el receptor de pantalla separado todavía rechazaba esta combinación de recursos.

### Traducción de instrucciones y llamadas de Windows

En ARM64, Black admite las permutaciones VEX de 128 y 256 bits de las familias VPERM2F128, VPERM2I128, VPERMD, VPERMPS, VPERMILPS, VPERMILPD, VPERMQ y VPERMPD en sus formas aplicables. Se contrastaron los selectores con [FEX para NEON de 128 bits](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/AVX_128.cpp#L1848-L1873) y su [cálculo de índices](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/Vector.cpp#L5027-L5107). Para PSHUFD, VPERMILPS inmediato y SHUFPS con la misma fuente se elige la operación NEON que ya coloca más elementos y se corrigen sólo las diferencias. El emisor distingue la mitad superior preservada de SSE y el borrado de VEX. CRC32 de SSE4.2 utiliza CRC32C cuando la CPU anfitriona dispone de la extensión. Las divisiones de 8 y 16 bits comprueban el divisor y el rango del cociente antes de escribir el resto y el cociente.

Frente a `ac36c92`, el barrido lineal de intervalos de funciones encontró 141 sitios adicionales traducibles. Al seguir el flujo desde la entrada de cada función se encontraron 125. Ambos recuentos son estáticos. Las [pruebas de permutaciones](../src/arm/vector/permute/tests.rs) cubren las 256 variantes del selector, registros solapados, operandos de memoria y fallos antes de escribir el destino.

Black implementa seis operaciones de GUID y 16 funciones del portapapeles siguiendo los contratos de [COM](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/combase/combase.c#L1388-L1472), [apertura y propiedad del portapapeles](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/server/clipboard.c#L361-L397) y [registro de formatos](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/win32u/clipboard.c#L477-L492) de Wine en Proton. Los siete módulos inspeccionados contienen 34 llamadas directas a 23 pares de módulo y función importada cubiertos por este lote. Los casos x64 son [ole-guid](../probes/ole-guid.c) y [clipboard](../probes/clipboard.c).

Cada sesión mantiene sus propios formatos, nombres registrados y bloques de memoria movible. El texto se convierte a petición. Quedan fuera los formatos gráficos y de archivos, el renderizado diferido y el intercambio con el portapapeles del anfitrión. La búsqueda de ProgID se limita a las clases del registro virtual de usuario. El proceso de Black no carga Wine, FEX ni Proton para ejecutar las pruebas.

### Comprobación de los búferes de Ghost con pantalla separada

La captura lineal `8200f14e` da las mismas 34.816 palabras en la prueba de una lista y en la variante con envíos separados. El segundo caso `cc40609b` [escribe en posiciones indirectas](dxil-bindings.md#escritura-indirecta-en-un-búfer-estructurado). Para sus cuatro despachos, Black y la compilación independiente de dxil-spirv sobre MoltenVK coincidieron con las 23.084 palabras del modelo de CPU. Los datos de entrada se generaron localmente. El cuadro de control del receptor verifica la presentación de 4.096 píxeles. Para demostrar una escena del juego aún hace falta validar su cadena completa de recursos, cálculos y dibujos.

En el M3 Pro se comparó la comprobación de índices con una versión que asignaba un vector y ordenaba en cada despacho. Se alternó el orden de las dos variantes durante tres pares de calentamiento y 31 pares medidos. Con 127 tareas y 127 destinos, la mediana pasó de 688,53 a 108,59 ns por comprobación. Con 127 tareas y 16.777.216 destinos, la ruta dispersa pasó de 742,83 a 574,49 ns. El ensayo sólo mide el trabajo de CPU previo al despacho. Se contrastaron 3.515.625 combinaciones de índices, límites y tareas omitidas con un comprobador independiente.

### Repetición del arranque entre dos compilaciones

La [comparación de arranque](../tools/compare-startup) toma dos rutas `verified_workspace` obtenidas con `tools/check-staged --keep`. Usar sólo compilaciones y ejecutables de confianza. En cada sentido, la primera versión registra las lecturas del reloj. La segunda se ejecuta con el mismo identificador de proceso y reproduce cada lectura en el mismo punto. Se comprueban el motivo de parada, el contador de instrucciones, las llamadas, la dirección de ejecución y una huella SHA-256 del archivo, la CPU, las regiones y la memoria. La comparación exige que el formato de depuración de CPU y regiones sea compatible entre versiones. Una parada prevista puede preceder a la primera imagen del juego.

```sh
export BLACK_EXPERIMENTAL_AVX=1 BLACK_EXPERIMENTAL_D3D12=1
tools/compare-startup "$anterior" "$actual" steam "$hades" "$castlevania"
tools/compare-startup "$anterior" "$actual" "benchmark thread boundary" "$ghost"
```

Para las bibliotecas de `ac36c92` y `14a7e59` se confirmó igualdad en ambos sentidos en los tres ejecutables. Las copias locales de Hades II y Castlevania llegaron a la petición de Steam tras 84.411.139 y 146.982.617 instrucciones. La comparación de Ghost se detiene antes de crear el primer hilo. Con nueve lecturas, hubo registros con 6.859.355 instrucciones y otros con 6.859.370. Cada reproducción conservó el recuento de su registro. Con relojes independientes, 15 pares hasta la primera llamada a Steam por juego mostraron cambios medianos de duración inferiores al 0,5 % en valor absoluto. En ese tramo los dos recuentos de Ghost también distan 15 instrucciones.

Para comparar la memoria se recorre toda la región, incluyendo el último bloque parcial. Se incorpora el tamaño total, más la posición y los bytes de cada bloque de 16 KiB que contiene algún valor distinto de cero. En el M3 Pro, en siete pares alternos después de un calentamiento, la mediana para registrar y reproducir el tramo de Ghost pasó de 5,04 a 0,70 s frente a procesar con SHA-256 también los ceros. El ahorro corresponde al verificador de la Mac.

La integración de `14a7e59` pasó 761 pruebas de Rust en Mac y 878 en laboratorio, más las cuatro y seis pruebas manuales de esos perfiles. También pasaron las 189 de Python, 12 del analizador de pipelines, 506 programas x64 y 245 casos de FEX. El APK independiente y la herramienta ARM64 se compilaron. Se verificaron 697 capturas de D3D11, cinco pares gráficos y 110 de 115 estados de D3D12. El perfil experimental tradujo 16 de 63 módulos DXIL de Ghost. El perfil predeterminado mantuvo seis.

Con FMOD y datos sintéticos, 21 pares por carga mantuvieron los hashes `53d46f73` y `3b3e4a2a`. En dos voces la variación mediana por par fue +0,07 % y en 32 voces con filtro fue +1,03 %. En ambos casos el intervalo del 95 % estimado por remuestreo incluía cero. Quedan pendientes los tiempos de cuadro, la salida de audio y los controles en Android con este código.

### Rutas, registro y operaciones vectoriales en 0e23f7c

El emisor ARM64 incorpora los desplazamientos y rotaciones BMI2, desplazamientos por elemento de AVX2, PTEST, VPTEST, VTESTPS y VTESTPD. Las 16 formas de VGATHER y VPGATHER conservan los elementos completados y su máscara si falla una lectura. El reintento usa los índices todavía activos. Se consultaron las rutas de [FEX para AVX de 128 bits](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/AVX_128.cpp#L2203-L2282) y de [operaciones vectoriales](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/Vector.cpp#L5883). Se mantiene la selección de capacidades de CPU del invitado. El recorrido estático desde las entradas de las funciones encontró otros 29 sitios traducibles y 15 intervalos completos entre Ghost, GameAssembly y FMOD.

Tres programas x64 cubren las familias de Windows implementadas a partir de los contratos de Wine que usa Proton.

- [pathenv](../probes/pathenv.c) comprueba la unidad virtual, las rutas PathCch y la expansión de variables de la sesión. El comportamiento de búferes cortos sigue las rutinas de [kernelbase](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/process.c#L1765-L1829) y [ntdll](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/env.c#L384-L455). Poder manipular un nombre UNC en memoria no implica acceso a la red. Se mantienen los límites de longitud de las cadenas del invitado.
- [reg-enum](../probes/reg-enum.c) verifica enumeración y metadatos de las claves virtuales, incluidos los dos símbolos de [registro](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/registry.c#L845-L1157) que faltaban entre las importaciones de FMOD. Las claves viven en memoria durante la sesión, sin vistas WOW64 independientes.
- [gdibits](../probes/gdibits.c) comprueba la orientación y el color de los mapas de bits de [GDI](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/win32u/dib.c), la lectura de píxeles de 1, 24 y 32 bits, los pinceles sólidos y el recorte de rectángulos. Se excluyen escalado, compresión y pinceles de patrón.

El verificador pasó 509 PE x64, 774 pruebas Rust predeterminadas, 891 en laboratorio y las diez ejecuciones manuales adicionales de los dos perfiles. Con el ejecutable verificado de esta versión se comprobaron las 96 cargas dispersas y los 235 casos de Wine. La comparación entre versiones mantuvo el estado del invitado con el reloj reproducido en los tres arranques. En 15 pares con reloj libre por título, el cambio mediano en el tramo hasta Steam frente a `14a7e59` fue +0,10 % en Castlevania, −1,13 % en Hades II y +0,96 % en Ghost. Los tres modos de comparación de memoria coincidieron en ocho repeticiones cada uno por juego.

En la prueba de audio se repitieron 21 pares por carga. Las muestras fueron idénticas. Las variaciones medianas por par fueron −0,47 % con dos voces y −0,13 % con 32 voces y filtro, con intervalos del 95 % que incluían cero. Estos tiempos de la Mac no predicen el rendimiento de una partida en la Legion.

### Validación conjunta en b200d24

El control completo con `--compare-lanes`, `--wine-paths`, `--dxil-probes`, `--display`, capturas, repetición y compilación Android tardó 131,56 s en la Mac con las dependencias y los PE en caché. Se ejecutaron las 191 pruebas de Python, 12 del analizador de pipelines, 509 programas x64, 341 casos de FEX y 235 de Wine. Pasaron 774 y 891 pruebas Rust de los perfiles predeterminado y de laboratorio. Se ejecutaron aparte las cuatro y seis pruebas manuales restantes. Se verificó la firma del APK ARM64 de DroidDeck Black sin instalarlo.

Para medir la generación de código se comparó el binario de Mac anterior al lote, `ac36c92`, con `b200d24` en el mismo M3 Pro. Se generó un PE por mezcla con 36 instrucciones sobre XMM0 repetidas 103.001 veces. Los selectores inmediatos se eligieron con los pesos de los doce más frecuentes del barrido local de cada módulo. Se comparó el vector completo con una permutación escalar calculada por separado. Se usaron SHUFPS en las mezclas de Hades II, Ghost, GameAssembly y FMOD, y PSHUFD en UnityPlayer y Bink. Se alternó el orden de los binarios y se aleatorizó el orden de las cargas. Se descartó el calentamiento y se midieron 29 pares por programa.

La mediana de los cambios de tiempo por par fue −16,77 % en la mezcla de Hades II, −6,70 % en Ghost, −12,24 % en GameAssembly, −16,51 % en FMOD y −3,38 % en Bink. En UnityPlayer la mediana fue +0,77 % y el intervalo intercuartílico fue de −3,75 % a +4,03 %. La distribución estática de selectores no informa cuántas veces se ejecutan por cuadro. Estos resultados no miden una partida ni el coste de la mezcla completa de audio.

## Traducción x64, compatibilidad de Win32 y etapas de teselación en 8eda9df

El lote se contrastó en el M3 Pro con el ejecutable de `b200d24`. Para reproducir el conjunto completo se usa `tools/check-staged` con las capturas privadas, `--compare-lanes`, `--wine-paths`, `--dxil-probes`, `--display`, `--replay` y `--legion-apk`. Se verificaron 532 programas Windows x64, 840 pruebas Rust predeterminadas, 958 de laboratorio, 192 de Python y 12 del analizador de estados. Se ejecutaron aparte las cuatro y seis pruebas Rust que requieren archivos privados. La comprobación y la firma del APK ARM64 de DroidDeck Black se realizaron en la Mac. El APK pasó de 5.923.558 a 7.234.355 bytes con el nuevo compilador y el resto de cambios.

Se contrastaron 341 casos de FEX y 235 de rutas de Wine. La nueva traducción incluye operaciones atómicas de memoria, extracción y depósito de bits, FMA alternada y aproximaciones de recíproco. Las pruebas de Windows cubren archivos virtuales, rutas del CRT, mapas de bits, formato de texto, dispositivos HID, audio WinMM y hashes SHA-256, SHA-384 y SHA-512. Se contrastaron la [reconstrucción de pila x64](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/unwind.c), el [formato de texto](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/user32/wsprintf.c) y la [salida de sonido](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/winmm/waveform.c). Quedan pendientes, entre otros, el desenrollado con manejadores de terminación activos y la captura de audio. La salida PCM de la sonda WinMM coincidió en tres ejecuciones de 2.048 cuadros estéreo con un receptor de audio en memoria.

En gráficos se conservaron los 697 casos D3D11 y cinco pares de etapas D3D12. El analizador aceptó 114 de los 115 registros de estado de Ghost, frente a 110 en la base. Aún falta un estado con shader de píxeles sin destino de color ni profundidad. Los bytes de las etapas de teselación de Ghost faltan en la captura. El [ensayo de teselación](../native/tessellation/README.md) verificó 4.096 píxeles de un programa propio en Vulkan.

De los 63 DXIL capturados, el perfil predeterminado sigue aceptando seis y el experimental pasó de 16 a 18 al admitir dos reducciones de grupo con salida float2. Dos casos adicionales con operaciones atómicas requieren reconvergencia máxima. Para validarlos se indica en `SPIRV_VAL_MAXIMAL` un spirv-val que admita el modo 6023, como el de SPIRV-Tools 2026.2. Con esos dos programas de cómputo y entradas sintéticas, el contraste con CPU verificó 983.040 palabras en 24 casos y detectó las 12 alteraciones intencionales. La ejecución en Adreno y las entradas reales de partida quedan por comprobar.

Con 15 pares alternados por ejecutable, la mediana del cambio de tiempo hasta la parada local fue +0,07 % en Castlevania, +0,39 % en Hades II y −1,22 % en Ghost. Los dos primeros solicitan abrir Steam y el tercero alcanza SteamAPI_RestartAppIfNecessary. Al repetir las entradas de reloj con `tools/compare-startup`, las tres comparaciones de estado, escrituras y páginas coincidieron en ocho ejecuciones cada una. En Ghost esta comprobación termina antes de crear el primer hilo.

En FMOD se alternaron 21 pares tras dos calentamientos con captura y verificación de muestras. Para 32 voces con filtro y reverberación el cambio mediano fue −0,03 % (intervalo bootstrap del 95 % de −0,56 % a +0,62 %). Para dos voces con reverberación fue −0,24 % (de −0,70 % a +0,37 %). Ambas mediciones son compatibles con una variación nula. Estas pruebas no miden cuadros por segundo.

## Compatibilidad de aplicaciones Windows en 03ec1ac

Black implementa composición UTF-16, asociación de contextos a ventanas y avisos de IMM32. El programa de prueba consulta el texto desde el procedimiento de ventana, lo confirma y lo cancela. Esta ruta admite texto suministrado por el programa. Quedan pendientes la interfaz de teclado de Android y la conversión lingüística. El analizador de informes HID admite lectura y modificación de botones, ejes y gatillos, conservando los campos ajenos al cambio. Se validó desde un PE durante 1.800 presentaciones con mando simulado. Se consultaron las referencias de [IMM32](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/imm32/ime.c) y [HID](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/hid/hidp.c).

Se probaron siete variantes de `crt-control` con llamadas de vuelta al programa, errores matemáticos, parámetros inválidos y terminación del invitado. El manejador de señales se limita a SIGABRT. El traductor experimental de cómputo admite una partición en dos listas mediante votación de un grupo de 64 hilos. Verifica la expresión de selección y los índices de escritura antes de reducir la condición mediante OR atómico en memoria compartida. El PE propio repartió 100 grupos en 60 y 40, conservó los centinelas y se rechazaron siete modificaciones de los shaders. La prueba con reconvergencia máxima se mantiene separada.

## Operaciones de bits y escalado de hilos en 3fe87fe

Se reconoce una copia de registro, un desplazamiento constante y una operación lógica entre el original y la copia. Si el resultado reemplaza la copia, ARM64 puede combinar el desplazamiento y la operación lógica en una sola instrucción. Si el programa conserva la copia desplazada, se guarda también ese registro. Las pruebas comparan los registros, los indicadores y el número de instrucciones x64 con la traducción individual para 32 y 64 bits.

La sonda [thread-scaling.c](../probes/thread-scaling.c) reparte cuatro secuencias independientes, con 4.194.304 iteraciones cada una, entre uno, dos o cuatro trabajadores. El control nativo usa Clang con pthreads y el PE usa MinGW con CreateThread. Ambos verifican `0x2e29249a`. El tiempo de Black incluye la compilación JIT y el arranque del invitado dentro de la VM. El control mide desde la creación de los hilos hasta su finalización. Usar la comparación entre binarios de Black para estimar el cambio del traductor y la variación dentro de cada serie para estudiar el reparto entre núcleos.

```sh
tools/check-thread-scaling --samples 21 --baseline "$anterior" --black "$actual"
tools/build-probe shift-logic
for mode in --compare --compare-pages --compare-stores
do
    "$actual" "$mode" target/shift-logic.exe
done
```

El M3 Pro produjo estas medianas en milisegundos con dos calentamientos y 21 pares por configuración. Se alternó el orden de los binarios y se varió el orden de los grupos. La última columna compara cada par antes de calcular la mediana.

| Trabajadores | Black 03ec1ac | Black 3fe87fe | ARM64 nativo | Cambio de tiempo en Black |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 65,246 | 31,516 | 26,002 | −51,66 % |
| 2 | 65,246 | 31,608 | 13,610 | −51,61 % |
| 4 | 65,208 | 31,598 | 6,995 | −51,52 % |

La VM aún alterna los hilos del invitado sobre un único hilo anfitrión. El control nativo escaló 3,72 veces con cuatro trabajadores. Las comparaciones deterministas se detienen al crear un hilo, por lo que también se usó la variante serie `shift-logic`. En ella coincidieron 184.549.434 instrucciones y el resultado en las tres modalidades de ocho repeticiones. La mejora corresponde a este patrón de bits. No se midió rendimiento frente a DroidDeck ni cuadros por segundo.

En 101 pares cortos, la mediana del cambio de tiempo fue +1,87 % en `scalar-pointer`, +1,27 % en `frame` y −1,29 % en `threads`. Al invertir el orden de los binarios en 61 pares, el anterior fue un 0,58 % más rápido en `scalar-pointer`. Con las constantes de bucle de [scalar-pointer.S](../probes/scalar-pointer.S) multiplicadas por veinte y 31 pares, el cambio del nuevo binario fue +0,06 % en la variante normal, +0,60 % en LONG y −0,10 % en FILTER. La diferencia observada en la ejecución corta no se mantuvo con la misma magnitud al ampliar la carga.

Se amplió el emisor con ENTER y LEAVE de 16 y 64 bits, incluidos los 32 niveles de anidamiento y la validación de accesos a la pila. Se consultaron el [despachador de FEX](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher.cpp) y sus casos de prueba. Las implementaciones de [consola](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/console.c) y [regiones GDI](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/win32u/region.c) usan un búfer privado y bandas de rectángulos disjuntos, respectivamente. Quedan pendientes una consola interactiva del anfitrión, la asociación a otros procesos y las transformaciones de región distintas de la identidad.

Pasaron 549 programas x64, 356 vectores de FEX, 235 casos de rutas de Wine, 864 pruebas Rust predeterminadas y 982 de laboratorio. Se ejecutaron aparte cuatro y seis pruebas que necesitan datos locales. Se verificaron la firma del APK y la arquitectura AArch64 de sus tres bibliotecas y del ejecutable de consola. Las pruebas del paquete se limitaron a compilación e inspección en la Mac.

## Ejecución multinúcleo y compatibilidad x64 en 638ea18

El [planificador](../src/vm/threads/parallel.rs) puede adelantar ciclos completos de todos los hilos ejecutables al final de un turno. Participan entre dos y ocho hilos, hasta el límite de CPU que informa el sistema. El [ejecutor ARM64](../src/native/parallel.rs) comprueba las instrucciones y los bytes actuales de cada bloque antes de iniciarlo. Cada trabajador usa su propia copia de los registros, incluidas las banderas y el control de redondeo. Los trabajadores acceden a la misma memoria en lectura y a una tabla independiente sin enlaces de salida. El hilo principal espera a que terminen antes de cambiar la memoria, los mapas o el código JIT.

Se admiten bucles de un solo bloque con salto condicional al principio. La lista incluye aritmética entera, operaciones lógicas, lecturas y una selección de SIMD. El contador de un bucle solo sirve para estimar cuánto trabajo asignar. Se verifican la dirección de retorno, las excepciones, el presupuesto restante y la cantidad de instrucciones de cada trabajador. Si falla alguna comprobación se descarta el lote completo. El planificador sigue por turnos a partir del mismo estado anterior al intento. Las escrituras, llamadas de Windows, esperas con plazo y trazas usan esta ruta cooperativa.

### Reproducción

En una Mac ARM64 de cuatro o más núcleos, con el binario de referencia compilado en el mismo equipo, ejecutar desde la raíz del repositorio

```sh
tools/mac-build
tools/check-thread-scaling --require-parallel --samples 21 --baseline "$BASELINE"
tools/check-fex-lanes --fex ../DroidDeck-Proton/FEX --mmx --strict --min-passed 96
tools/build-probe --parallel thread-read mmx-packed mmx-convert crt-streams crt-position nls nls-number
BLACK_PARALLEL=0 target/mac/release/black target/thread-read.exe
target/mac/release/black target/thread-read.exe
```

Con `tools/check-staged --thread-scaling "$BASELINE"` la medición se hace después de las demás pruebas. El verificador alterna el orden de los binarios y mezcla el número de trabajadores. Comprueba el valor devuelto, el hilo activo al terminar, la dirección de salida, las instrucciones, los bloques y las llamadas al sistema contra el mismo ejecutable con `BLACK_PARALLEL=0`. La sonda [thread-read](../probes/thread-read.c) ejecuta dos bucles diferentes sobre una tabla compartida y comprueba `0x268000016345678`. La sonda [thread-scaling](../probes/thread-scaling.c) distribuye 16.777.216 iteraciones y comprueba `0x2e29249a`.

La columna de CPU divide la suma del tiempo de CPU de los trabajadores por el tiempo de reloj de los lotes aceptados, incluida la creación de los hilos. Un cociente mayor que uno demuestra solapamiento. El tiempo de VM incluye la generación del código y también los tramos en serie. El control ARM64 con pthreads tiene un alcance distinto y permite estudiar la escala del equipo.

Mac M3 Pro, 21 pares por configuración después de dos rondas de calentamiento. Referencia de Black compilada con el árbol `3a28a14e` del verificador anterior. Las medianas en ms y el cambio relativo por pares se calculan por separado.

| Trabajadores | Black anterior (ms) | Black actual (ms) | Cambio de tiempo por par | CPU / reloj del lote | Control ARM64 (ms) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 31,541 | 31,523 | −0,05 % | Sin lote | 26,674 |
| 2 | 31,600 | 16,425 | −48,01 % | 1,991 | 13,329 |
| 4 | 31,570 | 8,814 | −72,11 % | 3,970 | 6,995 |

En la sonda de lecturas compartidas, 51 pares dieron 18,740 ms frente a 10,638 ms y un cambio mediano de −42,84 %. Las 51 ejecuciones nuevas fueron más rápidas. Las salidas al despachador pasaron de 1.044 a 30.

Los controles con 51 pares dieron 0,00 % en `frame`, −1,18 % en `scalar-pointer`, −0,05 % en `shift-logic` y +1,05 % en `threads`. Con el orden invertido en 101 pares, el anterior fue un 0,80 % más rápido en `threads`. Al alternar el planificador en el mismo binario durante 201 pares, las medianas fueron 826 µs en serie y 824 µs con la detección automática. Esta última prueba ejecuta seis cambios de hilo y ningún lote. El cambio mediano de −0,81 % quedó dentro de la desviación absoluta mediana de 3,20 puntos porcentuales.

La validación aislada completó 556 programas PE, 452 casos de FEX, 235 casos de rutas y entorno de Wine, 198 pruebas de herramientas y las pruebas de presentación y entrada de D3D11 y D3D12 en Mac. Las configuraciones normal y de laboratorio pasaron 905 y 1.023 pruebas de Rust respectivamente. Otras cuatro y seis pruebas que requieren archivos locales o mediciones se ejecutaron aparte y pasaron. Las configuraciones comparten pruebas. Las capturas mantuvieron la cobertura previa, incluido el límite de 19 de 63 DXIL en el modo experimental.

### Funciones e instrucciones

- Black traduce 76 operaciones enteras MMX adicionales y cuatro conversiones de pares de flotantes a enteros. [mmx-packed](../probes/mmx-packed.S) comprueba permutas, acumulación y operaciones entre registros. [mmx-convert](../probes/mmx-convert.S) comprueba el resultado y el control MXCSR. El verificador genera programas PE a partir de 96 casos locales de [FEX](https://github.com/FEX-Emu/FEX/tree/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/unittests/ASM) y coteja 342 palabras de 64 bits. Incluye el barrido de 256 selectores de PSHUFW. Quedan pendientes MOVNTQ, MASKMOVQ y 3DNow!.
- Las 42 entradas adicionales de archivos del CRT toman como referencia [msvcrt/file.c de Proton Wine](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/msvcrt/file.c). [crt-streams](../probes/crt-streams.c) comprueba cómo comparten posición los identificadores Win32, los descriptores y los flujos. [crt-position](../probes/crt-position.c) cubre posicionamiento, retroceso de caracteres, lectura segura y cambio de tamaño. La importación se limita a archivos síncronos de Black, con un flujo por descriptor. Se admiten texto ANSI y modo binario. El retroceso conserva hasta 8.192 bytes por flujo.
- Se agregaron 18 entradas Win32 para comparar texto, enumerar configuraciones regionales y formatear fechas, horas, números y moneda a partir de [kernelbase/locale.c de Proton Wine](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/locale.c). Las sondas [nls](../probes/nls.c) y [nls-number](../probes/nls-number.c) cubren llamadas de vuelta al invitado, parámetros de formato, tamaños y errores. Se admiten en-US, en y la configuración invariable, con CP1252 para ANSI. El redondeo opera directamente sobre los dígitos.

Estas referencias aportan comportamiento y datos de validación. El proceso ejecuta el generador ARM64 y las funciones nativas de Black. Las mediciones corresponden a programas de prueba en la Mac. El APK y las pruebas ARM64 para Android se compilaron sin usar la tablet.

## Operaciones de pila, atómicos y contratos en f6da1af

El [inventario actualizado](inventory/README.md) conserva la correspondencia con las tablas de FEX, las declaraciones de Wine y los componentes de Proton. La referencia CPU fue FEX 490bb02f en `OpcodeDispatcher.cpp`, incluidas las operaciones de pila, indicadores y aritmética con LOCK. La tabla de contratos procede de la revisión de proton-wine fijada en el inventario. Black emite instrucciones ARM64 y mantiene sus propios destinos de Win32.

En la Mac M3 Pro, la versión anterior se detuvo en la instrucción `pop qword ptr [rsp]` de [carry-stack](../probes/carry-stack.S). La nueva llegó al retorno esperado `0x43525931`. La variante `stack-loop` realiza un millón de llamadas y comprueba la suma `0x746a5a2920`. Se midieron los mismos PE con el binario verificado anterior de `staged150` y el nuevo de `staged152`. El dato es el contador `elapsed_us` que devuelve Black en cada ejecución. Se hicieron cinco calentamientos y 51 pares por PE.

| PE | Anterior (µs) | Actual (µs) | Cambio mediano por par | Desviación absoluta mediana (puntos porcentuales) |
| --- | ---: | ---: | ---: | ---: |
| stack-loop | 3.492 | 3.484 | −0,26 % | 0,55 |
| frame | 401 | 398 | −2,51 % | 5,11 |
| threads | 928 | 938 | +1,38 % | 5,41 |

Las tres diferencias son menores que su dispersión. En el trabajo fijo de hilos, los cocientes entre tiempo de CPU y tiempo de reloj fueron 1,989 con dos trabajadores y 3,953 con cuatro. Los cambios de tiempo frente al binario anterior fueron +0,50 % y +0,16 % respectivamente. No se midieron FPS ni contención simultánea sobre la misma palabra de memoria.

Para reproducir, `BASE` y `NEW` apuntan a los binarios de Black para Mac que se comparan. Los cinco grupos FEX y los 235 casos de Wine se comprueban también al generar el inventario. Los ensayos DXIL de `tools/check-staged --dxil-probes` necesitan `DXC`, `SPIRV_VAL` y, para reconvergencia, `SPIRV_VAL_MAXIMAL` con rutas absolutas si no se encuentran en el entorno.

```sh
tools/build-probe --parallel stack-loop frame threads carry-stack
tools/compare-probes --baseline "$BASE" --current "$NEW" --paired --samples 51 --warmup 5 target/stack-loop.exe target/frame.exe target/threads.exe
BLACK_MEASURE_LOCKED=1 cargo test --locked --offline --lib repeated_qword_updates_with_carry -- --nocapture
```

En un millón de iteraciones por operación con memoria alineada y un único escritor, la mediana de siete rondas calientes fue 3,379 ms con LOCK ADD, 3,459 con ADC, 3,458 con SBB, 3,312 con NEG y 3,240 con NOT. Las nuevas operaciones se validaron con un oráculo de 128 bits y reintentos forzados tras perder la reserva exclusiva en ADC y SBB.

## Rondas de CPU, Windows y gráficos

El [inventario de este corte](inventory/README.md) compara los mismos conjuntos de FEX, Wine y Proton con `f6da1af`. Se trabajó en la Mac M3 Pro con ejecutables PE x64 de prueba en Black. No se instaló software en la tablet. Los tiempos siguientes miden ejecución de sondas y rutinas concretas. La tasa de cuadros de un juego sigue sin medir.

### Instrucciones y estado del procesador

El despacho de SHLD y SHRD sigue la referencia de `FEXCore/Source/Interface/Core/OpcodeDispatcher.cpp`. El emisor emplea EXTR de ARM64 para desplazamientos constantes de 32 y 64 bits. Los de 16 bits usan una pareja rotada de 32 bits. Para recuentos por encima de 16 el resultado de x86 es indefinido. La prueba por bits comprueba la convención adoptada y sólo contrasta los indicadores definidos. La serie `--shifts` incluye los casos de FEX sobre CF en el límite de ancho y OF en SHRD.

El perfil virtual comparte tamaños de caché y topología con Win32. La identificación del núcleo proviene de la afinidad virtual de cada hilo. Con AVX experimental, los 832 bytes de XSAVE estándar abarcan x87, SSE y YMM. El formato compacto y el seguimiento del estado inicial quedan pendientes. RDRAND toma datos de la fuente del sistema y comunica el fallo con CF a cero. RDSEED permanece fuera de las capacidades anunciadas.

En x87 se conservan significandos extendidos y se usan cálculos de punto fijo para trascendentes. Para `tan(1)` el significando de Black termina en `2dc5` y el caso D9_F2 de FEX en `2dc6`. Una comprobación independiente con 80 cifras dio `2dc5` como valor representable más cercano. Queda por comprobar el error de las funciones trascendentes en el dominio completo. Los recíprocos iniciales de 3DNow! se calculan con división, con posibles diferencias respecto del hardware histórico. Las excepciones de conversión F16C siguen teniendo cobertura parcial en MXCSR.

En una primera medición con 31 pares alternados tras cuatro calentamientos, `x87.exe` pasó de 19.800 a 15.945 µs con el mismo resultado e instrucciones traducidas en todos los pares. Se añadió una ruta corta de FPREM para exponentes normales iguales. En la conversión VCVTPS2PH de YMM con redondeo hacia abajo, corregir los resultados de FCVTN mediante comparación ordenada en lugar de cambiar FPCR en cada paso redujo la mediana de 22,56 a 0,96 ms por millón de conversiones. Esa comparación usa la primera implementación de esta ronda como control, pues el corte anterior rechazaba la instrucción. Se comprobaron 12.288 conversiones dirigidas y el programa `vector-convert` devolvió `0x56454354`.

### Escrituras y excepciones

Se reprodujo una lectura de código obsoleto mediante dos vistas virtuales con los mismos bytes subyacentes. El bloque activo devolvía 1 tras modificar el inmediato a 42 por la segunda vista. Ahora termina antes de ejecutar la instrucción modificada y vuelve a traducirla. La prueba comprueba ambas configuraciones de separación de escrituras y dos maneras de declarar el código ejecutable.

El ensayo de contención usa registros, pilas y código JIT privados para cada hilo y una palabra común alineada. El código de ARM64 de Black ejecuta LOCK ADC, SBB, NEG y NOT con anchos de 8, 16, 32 y 64 bits. Se contrastaron 196.624 operaciones y sus indicadores contra una referencia serial y otras 32 con colisión forzada. Una pasada instrumentada independiente contó 2.981.847 reintentos en 16.777.232 operaciones con cuatro hilos. Estos números corresponden al emisor del corte anterior puesto a prueba en esta ronda. Los resultados no certifican TSO general ni habilitan escritores simultáneos en el planificador.

La sonda `vectored` registró dos manejadores x64, editó RIP, RAX, XMM0 e indicadores, y reintentó una división con el divisor modificado. Se contrastó la entrega con `dlls/ntdll/exception.c` y `dlls/ntdll/unix/signal_x86_64.c` de la revisión fijada de Wine. La entrada a un manejador no implica soporte completo de SEH. Las instrucciones privilegiadas se notifican al invitado sin efectuar operaciones de E/S del anfitrión.

### Servicios y presentación

- Se resolvieron reenvíos de exportaciones a DLL locales y servicios por nombre u ordinal, con detección de ciclos. Las pruebas de los 150 alias nuevos ejecutaron 66 operaciones en 17 módulos. Cada prueba acredita únicamente la operación ejercitada. El PE `api-contracts` resolvió XInput mediante su contrato y rechazó una función inexistente.
- El PE `timer-apc` verificó la entrega de callbacks de temporizador en esperas alertables con dos hilos. La mediana observada en la compilación de depuración fue 10,335 ms incluida la espera programada.
- DirectInput8 comparte el estado de los mandos con XInput e HID. La prueba de callbacks x64 enumeró dos mandos inyectados y comprobó adquisición y lectura. También se prueban desconexión y formatos. Faltan entrada en búfer, efectos y otros dispositivos.
- El loopback de WASAPI mezcla los flujos de Black en el formato del dispositivo virtual de salida. En un receptor de prueba en memoria se comprobaron 2.048 tramas estéreo por WASAPI y otras 2.048 por WinMM. La rutina de salida con paquetes de 480 tramas pasó de 276 ns de referencia a 277 ns con captura desactivada y 2,08 µs con captura activa. La sonda de control `audio-loopback` comprueba la interfaz o la ausencia del dispositivo. La variante de datos requiere el receptor de prueba local. No se accede al micrófono.
- El PS 6.6 que consulta dimensiones y lee una textura entera y los dos VS con acceso directo a descriptores dieron los 4.096 píxeles esperados en cada captura mediante geometría propia. Se redujo un VS de 1.535 a 1.410 palabras SPIR-V reutilizando validaciones, sin demostrar una aceleración de la traducción. Las medianas locales de traducción de los VS fueron 17,28 y 22,29 µs. Persisten limitaciones de índices no uniformes, vistas y presentación remota.

### Tiempos comparados con el corte anterior

Se alternaron 51 pares de ejecuciones tras cinco calentamientos con las compilaciones optimizadas de `f6da1af` y `a09b01f`. Los binarios PE fueron idénticos en ambos lados. Se mantuvieron el resultado y el número de despachos. Los dos tiempos son medianas independientes. La variación es la mediana del cambio porcentual dentro de cada par y la dispersión es su desviación absoluta mediana, en puntos porcentuales.

| Programa | Anterior en µs | Actual en µs | Variación por par | Dispersión | Pares con menor tiempo |
| --- | ---: | ---: | ---: | ---: | ---: |
| `x87` | 19.995 | 16.184 | −19,59 % | 0,81 | 51 de 51 |
| `stack-loop` | 3.493 | 3.495 | +0,03 % | 0,60 | 25 de 51 |
| `frame` | 394 | 396 | −0,98 % | 5,12 | 29 de 51 |
| `threads` | 865 | 865 | 0,00 % | 4,63 | 25 de 51 |

Sólo `x87` muestra una mejora consistente. La sonda de paralelismo conservó el resultado serial, con cocientes de tiempo de CPU sobre tiempo real de 1,989 con dos trabajadores y 3,961 con cuatro. La variación de tiempo frente al corte anterior fue de +0,37 % y −0,25 % respectivamente.

### Repetir los controles locales

`BASE` designa el binario optimizado de la revisión anterior y `NEW` el de esta ronda. Las pruebas de los servicios, la precisión y la invalidación se incluyen en la suite normal. Los ensayos temporizados se ejecutan por separado.

```sh
tools/build-probe --parallel double-shift x87 x87-math vector-convert xsave vectored api-contracts timer-apc audio-loopback raw12-uint raw12-vertex stack-loop frame threads
tools/check-fex-lanes --shifts --strict --min-passed 20 --black "$NEW"
tools/compare-probes --baseline "$BASE" --current "$NEW" --paired --samples 51 --warmup 5 target/{stack-loop,frame,threads,x87}.exe
BLACK_MEASURE_CONTENDED=1 cargo test --locked --offline --lib contended_exclusive_store_retries -- --nocapture
cargo test --locked --offline --lib -- --ignored --test-threads 1 --nocapture f16c_conversion_benchmark pfadd_chain_benchmark state_cost
```

## Validación del inventario en ARM64

El corte `b4344b0` se verificó en una Mac M3 Pro. El proceso de Black ejecuta PE x64 de prueba con su propio traductor. No se inició Wine, Proton, FEX, Steam ni ningún juego. La compilación cruzada de Android se comprobó en la Mac. La salida en un dispositivo físico sigue pendiente.

```sh
tools/mac-build
tools/build-probe --parallel
tools/mac-probes --reuse-pe
tools/check-paths --reuse-mac
tools/check-fex-lanes --fex ../DroidDeck-Proton/FEX --black target/mac/release/black --x87-f64 --strict --min-passed 131
tools/check-fex-lanes --fex ../DroidDeck-Proton/FEX --black target/mac/release/black --differences --strict
```

La última orden devuelve 1 mientras haya discrepancias. El generador del [inventario](inventory/README.md) exige que se hayan vuelto a ejecutar los 90 casos históricos y que los ocho resultados discrepantes correspondan a los nombres previstos. Las 82 coincidencias ya están en las series positivas. El perfil `--x87-f64` comprueba 290 valores de salida definidos por las pruebas de precisión reducida de FEX. Conserva la configuración propia de Black y exige igualdad de bits. Los otros diez grupos y las pruebas de rutas y entorno de Wine se reproducen con `tools/inventory`.

Pasaron las 580 sondas del conjunto principal y, por separado, el programa de rutas y el de procesos secundarios. Los conjuntos de Rust comparten pruebas. Pasaron 1.167 en la compilación normal y 1.285 en la de laboratorio, más 11 y 13 opcionales, respectivamente. Las opcionales requieren datos locales no publicados. La ejecución con imagen verificó también las pruebas de presentación de Direct3D 11 y 12 en la Mac.

| Ruta | Caso reproducible | Resultado y límite |
| --- | --- | --- |
| CPU | `segments` y `cargo test --locked --offline --lib vm::fetch` | Bases FS y GS por hilo, selectores y fallos de ejecución con la primera dirección inaccesible. La excepción 0xC0000005 contiene la operación 8 y conserva el RIP. Quedan los accesos a datos. |
| Cadenas | `cargo test --locked --offline --lib stos32` | STOS con 67h, DF y REP, límites de 32 bits, permisos y automodificación. La ruta de repetición procesa un elemento por paso. |
| Memoria | `nt-memory`, `heap-stress`, `iocp-race` | 4.200 nombres inexistentes de ntdll, 13 operaciones de memoria, cinco hilos en la prueba de heap y cuatro en la de IOCP. Falta el límite de trabajadores activos por puerto. |
| Procesos | `tools/check-paths --reuse-mac` | El PE secundario y su padre devuelven el control en el montaje de prueba. Resultado global `0x50454348`. Se restringe la apertura a programas PE locales. |
| Audio | `xaudio`, `dsound`, `mf` | Mezcla PCM, remuestreo, callbacks, posiciones 3D y referencias de muestras. En WAV se retiene la primera muestra durante nueve lecturas adicionales. La última liberación debe devolver cero para ambas selecciones de pista. |
| Vídeo | `dshow`, `mf` | Búsqueda de cuadros AVI BI_RGB de 24 y 32 bits. El grafo pausado necesita reproducción continua y códecs. |
| Gráficos | `vkguest`, `wgl`, `ddraw`, `d3d9` | Vulkan admite 36 funciones de la versión 1.0 y la consulta de versión. Se comprobaron tres copias de memoria. WGL requiere CGL en Mac. Direct3D 9 rasteriza triángulos pretransformados en CPU, sin presentación de la cadena de intercambio. |

Las referencias Win64 de memoria proceden de [las funciones de ntdll](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/string.c) y [las pruebas de Wine](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/tests/rtl.c). Para instrucciones condicionadas a características del procesador se contrastaron [XBEGIN](https://www.felixcloutier.com/x86/xbegin), [UMWAIT](https://www.felixcloutier.com/x86/umwait) y [RDPMC](https://www.felixcloutier.com/x86/rdpmc). Se conserva la diferencia entre despachar la excepción a un manejador y ejecutar la operación.

### Presión sobre la caché de traducción

```sh
tools/build-probe jitset-pressure
BLACK_PROFILE=1 target/mac/release/black target/jitset-pressure.exe
target/mac/release/black --compare target/jitset-pressure.exe
```

La prueba recorre tres veces 65.568 bloques pequeños. Debe devolver `0x30060` tras 590.121 instrucciones x64, sin importaciones. Se comprueba el resultado y se permiten hasta 70.000 compilaciones. Antes, el aumento de 12 a 64 MiB de código generado dejaba intacto el límite de 65.536 entradas. Black también permite hasta 131.072 entradas cuando observa 64 direcciones repetidas en una ventana de 128 muestras. Se toma una de cada 16 direcciones por hash. El límite inicial se conserva para programas pequeños.

En dos compilaciones que aislaban este cambio, nueve pares con orden alternado tras uno de calentamiento dieron estos resultados. Las dos ejecuciones produjeron el mismo resultado. Los contadores de perfil se obtuvieron aparte.

| Medida | Límite anterior | Límite adaptativo |
| --- | ---: | ---: |
| Bloques compilados | 196.708 | 66.642 |
| Bloques expulsados | 131.172 | 1.072 |
| Recompilaciones | 131.137 | 1.071 |
| Tiempo de ejecución mediano | 691,633 ms | 248,394 ms |
| Pico de memoria residente mediano | 42.909.696 B | 42.893.312 B |

La mediana de las variaciones por pareja fue −65,48 % y la desviación absoluta mediana fue 1,37 puntos. Con 6.144 bloques y tres pasadas, 15 pares dieron −1,01 % con una desviación de 2,08 puntos. En ambos casos pequeños hubo 6.147 compilaciones, cero expulsiones y un pico mediano de 14.073.856 bytes. Estos tiempos miden la VM durante esa carga sintética. No estiman FPS.

### Control de rutas frecuentes

Se alternaron 51 pares de ejecuciones tras cinco calentamientos de cada sonda. Para repetir la comparación, indicar los dos binarios de Mac optimizados en `BASE` y `ACTUAL`.

```sh
tools/compare-probes --baseline "$BASE" --current "$ACTUAL" --paired --samples 51 --warmup 5 \
  target/stack-loop.exe target/frame.exe target/threads.exe target/x87.exe target/semaphores.exe
```

| Sonda | `a09b01f` en µs | `b4344b0` en µs | Mediana por pareja | Desviación absoluta mediana en puntos |
| --- | ---: | ---: | ---: | ---: |
| stack-loop | 3.575 | 3.555 | −0,10 % | 0,77 |
| frame | 440 | 436 | −1,13 % | 2,92 |
| threads | 923 | 911 | +2,10 % | 6,16 |
| x87 | 16.325 | 16.175 | −0,69 % | 0,80 |
| semaphores | 9.402 | 8.524 | −9,30 % | 1,36 |

La primera integración de la herencia entre procesos aumentó el tiempo de la prueba de semáforos un 2,92 % en 101 pares. La corrección reutiliza hasta 64 objetos anónimos locales sin referencias externas, con exclusión de objetos compartidos o nombrados. El tiempo disminuyó en 50 de los 51 pares finales con resultado `0x9000` y 147.466 despachos. Las otras cuatro variaciones quedaron dentro de la dispersión medida. Las pruebas de trabajo paralelo equivalentes a la referencia en serie dieron relaciones entre tiempo de CPU y tiempo real de 1,977 y 3,843 con dos y cuatro trabajadores.

## Vistas ejecutables y compatibilidad Win64 en 4478dce

El 14 de diciembre de 2026 en la Mac M3 Pro, el árbol `b09f46a4434283584a1c2d78c043fb334d8891a3` pasó 1.190 pruebas del núcleo, 1.308 de laboratorio, 248 de herramientas y 583 programas PE, incluidos 90 casos negativos. Las 11 y 13 pruebas opcionales pasaron por separado. Los conjuntos se solapan. También pasaron 235 vectores de rutas y entorno, 1.989 programas x64 de FEX y los controles de gráficos, presentación y compilación cruzada de Android. No se usaron dispositivos ni se iniciaron juegos.

El primer ensayo de alias falló al escribir por la imagen principal y al quitar una vista que ya tenía un enlace. El traductor protege las páginas compartidas en su tabla privada y revisa las vistas ejecutables antes de entrar al código. La suite completa detectó además que sincronizar después de publicar un enlace lo descartaba al liberar una reserva alineada. La corrección conserva el enlace hasta que se reutilizan los bytes.

```sh
cargo test --offline --locked --lib -- alias_tests recycling_aligned_allocations_invalidates_executable_padding
tools/mac-probes map-name token-info user-input mf gdibits
```

Las cinco sondas comprueban respectivamente las rutas de vistas, la identidad virtual, el texto y las opciones de accesibilidad, Microsoft ADPCM en WAV y la conversión de mapas de bits a una paleta de 8 bits. La captura instrumental registró 50 resoluciones adicionales sin perder ninguna de la versión anterior.

Con el protocolo de 51 pares y cinco calentamientos de la sección anterior, las medianas de variación frente a `b4344b0` fueron −0,66 % en stack-loop, +2,52 % en frame, +1,85 % en threads, +0,59 % en x87 y +4,57 % en semaphores. Las primeras cuatro quedaron dentro de su dispersión. En semaphores las 51 ejecuciones tardaron más, con medianas de 8.786 y 9.183 µs y 147.466 despachos en ambas versiones. Se conserva como caso de regresión para medir el despacho de objetos de sincronización.

## Teclado y sincronización en 4e94159

El 14 de diciembre de 2026, el árbol `d65a9f29e4aa4977a40fc14efc4adbef578ff4c3` pasó 1.206 pruebas del núcleo y 1.324 de laboratorio. Las 11 y 13 opcionales pasaron por separado. Se aprobaron 248 pruebas de herramientas y 587 programas PE con 90 casos negativos. También se verificaron los 235 vectores de rutas y entorno, 1.989 ASM x64, gráficos y presentación en Mac y compilación cruzada de Android. Las dos capturas del inventario fueron idénticas y sumaron 84 resoluciones sin pérdidas frente a `4478dce`.

```sh
tools/mac-probes kbd-layout kbd-reg dead-keys keyboard-event
x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -fno-builtin -nostdlib -Wall -Wextra -Werror \
  -DKEY_POLL_BENCH -Wl,--entry,entry,--no-insert-timestamp probes/keyboard-event.c \
  -luser32 -lkernel32 -o target/key-poll.exe
tools/compare-probes --baseline "$BASE" --current "$ACTUAL" --paired --samples 51 --warmup 5 \
  target/stack-loop.exe target/frame.exe target/threads.exe target/x87.exe target/semaphores.exe target/key-poll.exe
```

La distribución y la composición de teclas se prueban por hilo para US y US internacional. SendInput administra el teclado virtual del invitado. Quedan pendientes otras distribuciones, AltGr y la integración con teclados físicos.

| Sonda | `4478dce` en µs | `4e94159` en µs | Mediana por pareja | Desviación absoluta mediana en puntos |
| --- | ---: | ---: | ---: | ---: |
| stack-loop | 3.537 | 3.569 | +0,17 % | 1,23 |
| frame | 428 | 421 | −1,64 % | 3,93 |
| threads | 1.031 | 1.044 | +2,12 % | 6,30 |
| x87 | 16.961 | 17.140 | +1,56 % | 1,54 |
| semaphores | 9.138 | 2.965 | −67,57 % | 0,53 |
| key-poll | 13.159 | 1.219 | −90,71 % | 0,15 |

El despacho especializado de creación y cierre de objetos conserva las comprobaciones de permisos. Semaphores mantuvo los 147.466 despachos y tardó menos en los 51 pares. Key-poll comprueba 65.536 consultas sin teclas pulsadas. La versión anterior devolvía cero fijo y la actual consulta el estado. La sonda normal comprueba las transiciones entre hilos. Un segundo ensayo de x87 con 101 pares confirmó una regresión del 1,77 % con dispersión de 1,09 puntos. La causa sigue abierta. Son tiempos de cargas sintéticas de la VM.

## Instrucciones vectoriales y pila x87 en 6226e44

El 14 de diciembre de 2026 se comprobó el árbol `4b6c2bc15737edd832c289067f752ed227d16254` en la Mac M3 Pro. Pasaron 1.216 pruebas del núcleo, 1.334 de laboratorio, las 11 y 13 opcionales por separado, 261 de herramientas y 587 programas PE. También se verificaron las 235 pruebas de rutas y entorno, los shaders y la presentación en Mac y la compilación cruzada de consola y APK para Android ARM64. No se usó ningún dispositivo.

Las nuevas series suman 193 programas x64 con 1.573 valores de 64 bits. Se conserva cada resultado de registro de la fuente. La validación comprueba el resultado del programa sin imponer la política interna de caché de FEX. Las tres últimas órdenes reproducen diferencias conocidas y devuelven 1. El inventario exige los nombres y resultados de diagnóstico previstos.

```sh
tools/check-fex-lanes --bugs --strict --min-passed 69
tools/check-fex-lanes --precision --strict --min-passed 37
tools/check-fex-lanes --isa --strict --min-passed 87
tools/check-fex-lanes --differences --strict
tools/check-fex-lanes --bugs-diff --strict
tools/check-fex-lanes --precision-diff --strict
```

La compilación de referencia rechazaba siete casos de la serie ISA. La nueva admite SCAS con direcciones de 32 bits, NOP reservados, CLDEMOTE como indicación de caché, VNNI INT8 e INT16, IFMA y SHA512. La última familia requiere la extensión sha3 del anfitrión. Estos cambios no activan sus indicadores CPUID. Las rutas de 80 bits de FLD y FSTP transfieren diez bytes después de comprobar el acceso. El caso de pila llena o vacía conserva el tratamiento de excepciones. Se contrastaron todas las posiciones de la pila con cuatro patrones de etiquetas y excepciones enmascaradas y sin máscara.

Con 51 pares y cinco calentamientos en cada prueba, la variación mediana de x87 frente a `4e94159` fue −3,87 % con desviación absoluta mediana de 1,44 puntos. Las medianas pasaron de 17.043 a 16.373 µs y 47 pares favorecieron la nueva versión. En otra comparación aislada sobre el mismo código, antes y después de emitir las transferencias, la mediana por par fue −2,26 % y la dispersión 0,76 puntos. Frente a `4e94159`, las demás sondas quedaron dentro de su dispersión, con −0,74 % en stack-loop, +0,70 % en frame, −1,84 % en threads, +0,46 % en semaphores y +0,25 % en key-poll.

## Retornos x64 y pruebas de límites de página en 4aa866f

El árbol `43cdc80964e2f7dd593f8b0b34bb8e0de3e713e6` pasó la validación aislada en la Mac M3 Pro el 14 de diciembre de 2026. Se comprobaron 1.220 pruebas del núcleo y 1.338 de laboratorio, las 11 y 13 opcionales de cada configuración, 291 de herramientas, 587 programas PE y 235 casos de Wine. También pasaron la presentación de Direct3D 11 y 12 entre procesos, las siete pruebas DXIL y la compilación de la consola y el APK de laboratorio de Android ARM64. Se inspeccionaron las dependencias ELF. No se instaló el APK ni se ejecutaron juegos.

IRETQ valida las cinco posiciones de la pila antes de restaurar IP, SP y flags. Se limita a las selecciones de usuario Win64 con el mismo nivel de privilegio. CPUID publica ABM tras comprobar LZCNT y POPCNT de 16, 32 y 64 bits con sus indicadores. Las nuevas indicaciones de precarga se aceptan sin forzar tráfico de memoria.

```sh
tools/check-fex-lanes --isa --strict --min-passed 91
tools/check-fex-lanes --root --strict --min-passed 22
tools/check-fex-lanes --more --strict --min-passed 12
tools/check-fex-lanes --flags --strict --min-passed 2
tools/check-fex-lanes --widths --strict --min-passed 14
tools/check-fex-lanes --smoke --strict --min-passed 18
tools/check-fex-lanes --smoke-bugs --strict --min-passed 11
tools/check-fex-lanes --isa-diff --strict
tools/check-fex-lanes --widths-diff --strict
```

Las cinco primeras series incorporan 54 resultados nuevos. Las 14 matrices de ancho ejercitan 1.562 pares de accesos a ambos lados de una página sin comprometer. Comprueban el marcador RAX de FEX y detectan accesos excesivos. No miden la precisión aritmética ni detectan todos los accesos demasiado cortos. Las dos series sin RegData sólo comprueban llegada al marcador final. Las dos últimas órdenes devuelven 1 de forma deliberada. Para SLDT, Black escribe cero en RBX y la referencia conserva 0x41424344 en la mitad alta. La matriz DDD usa PFRCPV y PFRSQRTV de Geode y se detiene con 0xc000001d.

La comprobación de programas FEX en tres procesos tardó 25,79 s frente a 58,69 s en el corte anterior, con distinta carga de compilación. La validación completa tardó 249,32 s. En 51 pares alternados con cinco calentamientos frente a `6226e44`, las variaciones medianas quedaron dentro de la desviación absoluta mediana para stack-loop (−0,17 %), frame (+1,18 %), threads (+1,90 %), x87 (−0,14 %) y semaphores (+1,23 %). En key-poll se midieron −6,02 % y −4,54 % en dos series. La ruta de teclado no cambió en este corte. No se atribuye un cambio de rendimiento en juegos a estas mediciones.

## Memoria compartida, mandos y esperas en 191bc86

La comprobación del árbol `7fec118f33317ca8b41c481f97e400eb5d341221` terminó en 341,70 s el 14 de diciembre de 2026. Pasaron 1.236 pruebas del núcleo y 1.354 de laboratorio, las 11 y 13 opcionales de cada configuración, 291 pruebas de herramientas, 593 PE, 235 casos de Wine, 21 shaders D3D11, 45 pares D3D12, siete pruebas DXIL y ambas presentaciones entre procesos. El conjunto reconstruido de 684 archivos PE produjo un inventario idéntico al de control. La compilación de Android y la inspección ELF se realizaron en Mac, sin instalación ni ejecución física.

Se ejecutaron seis PE nuevos sin CRT en la Mac M3 Pro. La prueba de DirectInput8 activa la clase por COM, comprueba el mismo IUnknown desde las interfaces ANSI y Unicode, y verifica que dos objetos se inicializan de forma independiente. La prueba de vallas usa dos hilos de Windows que se alternan, una cola de comandos y señales posteriores para una valla y para conjuntos ANY y ALL sin evento. No mide latencia de renderizado ni implementa una espera futura entre dos colas de GPU.

Las secciones sin archivo comparten páginas de la memoria de Black. Las vistas conservan permisos independientes y el almacenamiento se recupera al cerrar el último identificador y desmontar la última vista. La prueba ejecuta código por una vista después de modificarlo por otra. Al validar el comportamiento de Proton se comprobó también una reserva fija por encima de 64 TiB del espacio invitado y la respuesta de DXGIGetDebugInterface1 con un GUID ilegible. Se repitió con BLACK_LOG=1 para comprobar el diagnóstico.

```sh
tools/build-probe dinput-com fence-wait fixed-high dxgi-debug map-pages iocp-apc
target/mac/release/black target/{dinput-com,fence-wait,fixed-high,dxgi-debug,map-pages,iocp-apc}.exe
BLACK_LOG=1 target/mac/release/black target/dxgi-debug.exe
for pe in dinput-com fixed-high dxgi-debug map-pages; do
    target/mac/release/black --compare-stores "target/$pe.exe"
done
x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -nostdlib -Wall -Wextra -Werror \
    -Wl,--entry,entry,--no-insert-timestamp -DIOCP_BENCH probes/iocp-race.c -lkernel32 -o target/iocp-throughput.exe
```

La prueba Rust de IOCP distingue el puerto asociado de otro con el mismo número reutilizado. La sonda x64 verifica el orden de las llamadas. Tras entregar APC de usuario y temporizador, la espera alertable devuelve FALSE y publica WAIT_IO_COMPLETION, incluso si la función invitada cedió el turno y escribió otro error. Se mantuvieron los límites del planificador cooperativo. El límite de trabajadores activos por puerto queda pendiente.

Se contrastó la mediana de cambios por pareja con cinco calentamientos y 51 pares alternados frente a `4aa866f`. El bucle de 10.000 paquetes comprueba el resultado 0x2fadcf8. Al añadir la asociación de cada hilo con un puerto, el tiempo subió un 2,03 % en la prueba inicial. Se añadió el despacho de PostQueuedCompletionStatus a las rutas de importación que conservan los enlaces del traductor y comprueban el destino del último error. El tiempo bajó un 21,92 % en una compilación intermedia. En el árbol aislado final, las medianas de tiempo de VM fueron 4.765 y 3.684 µs. La mediana por pareja fue −24,35 % con desviación absoluta mediana de 3,49 puntos y las 51 parejas favorecieron la nueva versión. Las otras seis sondas se mantuvieron dentro de su dispersión. La medición no incluye tiempos de fotograma de juegos.

## Identidad del proceso, hilos cancelados y escritorio en ARM64

La revisión `0d540ca` se probó en M3 Pro el 14 de diciembre de 2026. La sonda de identidad comprueba AMD64 en el entorno inicial y en las dos variantes de GetSystemInfo. El hijo de `check-paths` recibe un alias en la línea de órdenes. El nombre del módulo, el PEB y los punteros de la CRT deben seguir identificando el PE real. La sonda de mapeo copia la imagen del programa y consulta la protección de su punto de entrada sin ejecutarlo. Una vista de datos se mantiene como MEM_MAPPED.

```sh
tools/mac-build
tools/mac-probes registry map-pages breakpoints break-unhandled sync-killed user32-bounds
tools/check-paths --reuse-mac
cargo test --locked --offline --lib -- amd64_ child_argv_alias mapped_pe_bytes cache_reuses_only_decoded killed_ partially_live shared_release fullscreen_cursor clip_cursor_preserves offscreen_edges us_scan_table
```

En el binario anterior, `sync-killed` devolvía 3. Ahora devuelve `0x57414b45`. Tras terminar un hilo secundario bloqueado o suspendido se comprueba la liberación de su pila, la disponibilidad del código de salida y que los hilos restantes mantengan sus ranuras TLS y sus esperas. El planificador distingue la contención de los lectores y escritores de un SRW. La prueba del heap conserva un bloque por grupo y vuelve a llenar todos los huecos sin comprometer más memoria. La pila integrada del primer hilo y los recursos privados creados por las DLL tienen otro ciclo de vida.

`user32-bounds` devuelve `0x55334244`. La ventana mantiene el área cliente en los cuatro bordes y la posición del cursor se puede fijar en una línea o un punto. Un rectángulo invertido falla sin cambiar el confinamiento anterior. Se verifica también el último código de exploración de la tabla estadounidense. El escritorio probado tiene un solo monitor virtual.

La sonda `breakpoints` atiende 1.024 excepciones y devuelve `0x494e5433` sin añadir una traza por excepción. Sin manejador se exige el diagnóstico de `0x80000003`. La prueba de caché ejercita dos bloques a ambos lados de una página ausente o inaccesible con y sin enlaces del traductor. El inventario recoge 13 equivalencias adicionales, varias de ellas verificadas sobre rutas ya existentes.

En la compilación aislada pasaron 1.250 pruebas del motor y 1.368 de laboratorio. Se ejecutaron por separado 11 y 13 pruebas opcionales respectivamente. Las 597 sondas PE, los 235 casos de rutas y entorno, las siete pruebas DXIL, la presentación de D3D11 y D3D12 y las 292 pruebas de herramientas dieron el resultado previsto. El inventario conservó las 2.236 coincidencias de registros de FEX y agregó 56 resoluciones por programa sin pérdidas.

Se alternaron 51 parejas por sonda con cinco calentamientos frente a `191bc86` mediante `tools/compare-probes --paired --samples 51 --warmup 5`. Las medianas por pareja en las nueve pruebas quedaron entre −1,07 % y +0,97 %, dentro de su dispersión. En sincronización la variación fue −0,51 % con desviación absoluta mediana de 1,57 puntos. En hilos fue +0,97 % con 5,15 puntos y en heap −0,05 % con 3,15 puntos. Los recuentos de despachos se mantuvieron. La prueba de 21 muestras confirmó trabajo paralelo con dos y cuatro trabajadores. Estas mediciones no permiten inferir FPS.

El APK de laboratorio de DroidDeck Black y el ejecutable ARM64 se generaron del mismo árbol. Se comprobó la firma del APK, el paquete independiente y la arquitectura y las dependencias directas de los ELF mediante `tools/check-android-runtime`. No se instaló la revisión ni se inició Steam o un juego.

## Memoria virtual, entrada y ciclo de vida de la presentación en ARM64

La revisión `c43f261` se probó en la Mac M3 Pro el 14 de diciembre de 2026. `guest-map` comprueba cuatro recorridos por 512 reservas altas de memoria, huecos, una vista de archivo y la imagen PE. Contrasta VirtualQuery con VirtualQueryEx y devuelve `0x4d415036`. Black consulta el dueño y la base siguiente con dos búsquedas por rango en el árbol ordenado de reservas. Conserva las comprobaciones de ventanas activas.

```sh
tools/mac-build
tools/mac-probes guest-map pool-exit cursor-warp
tools/inventory --check-reviews
x86_64-w64-mingw32-gcc -std=c11 -Os -Wall -Wextra -Werror -nostdlib -fno-stack-protector \
    -Wl,--entry,entry,--no-insert-timestamp -DCURSOR_WARP_BENCH -o target/cursor-bench.exe probes/cursor-warp.c -luser32 -lkernel32
BLACK_MAX_BLOCKS=1000000 tools/compare-probes --baseline "$BASELINE" --current target/mac/release/black \
    --paired --samples 51 --warmup 5 target/guest-map.exe target/cursor-bench.exe
for sanitizer in address,undefined thread; do
    c++ -std=c++20 -O1 -g -Wall -Wextra -Werror -fsanitize="$sanitizer" probes/screen-frames.cpp -o target/screen-frames
    target/screen-frames
done
```

Con `BASELINE` apuntando al motor ARM64 de `0d540ca`, la mediana de ejecución de `guest-map` bajó de 5.460 a 1.734 µs. Los 51 pares favorecieron la versión nueva. La mediana por pareja fue −68,59 % con desviación absoluta mediana de 0,96 puntos. Se mantuvieron los 10.437 despachos y el resultado. En el movimiento del cursor la variación fue −0,71 % con una dispersión de 1,43 puntos. Estos tiempos miden el código de las sondas.

`pool-exit` termina con tres hilos, cinco cambios y retorno `0x54580002`. Antes se quedaba sin hilo ejecutable. Se conserva el estado de salida del último hilo de usuario, se espera a las devoluciones de llamada activas y se retiran los trabajadores inactivos. `cursor-warp` devuelve `0x43575250`. Comprueba WM_MOUSEMOVE entre hilos, captura y desplazamientos relativos y absolutos sintéticos. Se verificó asimismo la selección de ventanas con huecos en su región. La sonda no incluye botones ni WM_INPUT.

El cargador diferencia la importación de Vulkan local del identificador explícito de sistema incluso si se carga después. Se comprobó la consulta de XInput desde DllMain con el mando ausente y tras su conexión simulada. Las pruebas de sincronización verificaron una sola señal de espera por dirección y la publicación de 8.192 pares de punteros alineados entre dos hilos físicos con bloques ARM64 traducidos y control negativo. Sigue pendiente verificar el orden de memoria general y escritores invitados concurrentes.

La prueba nativa de pantalla usa el código de producción de `android/frame_session.h` con sockets locales, 64 reconexiones y objetos gráficos simulados. Incluye terminaciones fuera de orden y la desvinculación de sesiones con avisos pendientes. Pasó con los dos grupos de sanitizadores. La ejecución física se documenta por separado en [Legion](legion.md).

Pasaron 1.270 pruebas del motor, 1.388 de laboratorio, 296 de herramientas y 600 sondas PE con 91 negativos esperados. También pasaron por separado 11 y 13 pruebas opcionales, 235 casos de rutas y entorno, las siete pruebas de DXIL y las dos rutas de presentación. Dos generaciones del inventario produjeron el mismo ZIP. Se añadieron once equivalencias de Proton verificadas y 51 resoluciones por programa sin pérdidas. La prueba de escalado midió una relación CPU/tiempo real de 1,926 con dos trabajadores y 3,387 con cuatro.

En Apple M3 Pro ARM64, `tools/measure-threads --runs 15 target/release/black` dio medianas de pared de VM de 288,63 / 156,43 / 83,07 / 56,19 ms con 1 / 2 / 4 / 8 trabajadores y CPU total del proceso de 291,67 / 306,61 / 316,21 / 358,61 ms. Las cuatro configuraciones devolvieron `0xbd3fcc14`. Con cuatro hilos se alcanzó 3,47× frente al objetivo de 3,5×. El mezclador simulado llevó la pared a 290,93 ms (+0,80 %). En 151 pares frente a `feebac9`, la salida por PAUSE pasó de 19,43 a 10,69 ns y GetCurrentThreadId de 26,62 a 21,59 ns por llamada. Con otras compilaciones activas, 51 vueltas dieron 894,32 y 114,76 ms con uno y cuatro trabajadores. La competencia por CPU distorsiona ese cociente. `BLACK_PARALLEL=0` conserva la ejecución en serie. Son sondas sintéticas sin medición de cuadros.
