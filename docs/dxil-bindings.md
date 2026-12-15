# Validación opcional de descriptores de cómputo

## Ejecución en dos procesos

El perfil `lab` incluye las cuatro opciones DXIL de Black en el ejecutable que carga el PE y en el receptor gráfico. Las activa tanto en macOS como al compilar el ejecutable ARM64 y el APK de laboratorio para Android. El receptor vuelve a traducir el DXIL y valida los recursos y el tamaño del despacho. Los programas de subgrupo siguen sujetos a las capacidades de Vulkan de la GPU.

`tools/check-display12` prueba `csheap12-guarded-lab`, `csheap12-conditional-lab`, `csheap12-wave-lab`, `csheap12-wave-heap-lab`, `csheap12-typed-lab`, `csheap12-quad-lab`, `csheap12-masked-lab` y `csheap12-grid-lab` sin instalar nada. Cada PE verifica cinco imágenes de 64 × 32. La prueba comprueba además el número de transferencias y el tamaño de los datos leídos. Los módulos proceden del HLSL propio de `probes/dxil`. Para regenerarlos con DXC se usa el mismo comando de [las pruebas DXIL](../probes/dxil/README.md).

La prueba de cuadrícula comprueba cuatro lecturas GatherRed con desplazamientos constantes. Black desenrolla dos bucles únicamente si verifica los contadores, la salida y los acumuladores. `tools/check-dxil-grid --black target/mac-lab/release/black` necesita DXC y spirv-val. Valida el SPIR-V, rechaza quince variantes incompatibles y comprueba el límite de los descriptores. La prueba de dos procesos compara 10.240 píxeles con el cálculo de la CPU, incluidas las muestras en los bordes.

La [reducción de cuadrícula](../probes/dxil/reduce.hlsl) agrupa cuatro invocaciones vecinas y escribe dos imágenes RGBA8. Black verifica que las cuatro consulten la máscara en la misma coordenada, que las sumas combinen los ejes X e Y y que las escrituras compartan destino dentro de cada grupo de cuatro. Todas las invocaciones alcanzan las barreras del grupo de trabajo, incluidas las que seleccionan el color de reserva. Sólo una por cada grupo de cuatro escribe. `csheap12-reduce-lab` compara los 4.096 píxeles de ambas salidas con la referencia de CPU. Las variantes con un solo eje repetido, máscara por invocación o destino distinto se rechazan.

En esta reducción, hasta cuatro intercambios consecutivos de valores flotantes en el mismo eje comparten una barrera. Cada valor ocupa una región propia de la memoria del grupo. Si un valor depende de una lectura anterior o hay instrucciones intermedias, Black inicia otro grupo de intercambios. La prueba comprueba que se emiten dos barreras, una por eje, y que los píxeles siguen coincidiendo con la referencia.

El [filtro de máximos](../probes/dxil/window.hlsl) recorre un rectángulo por píxel. Black verifica los dos límites inclusivos, los incrementos unitarios y el acumulador de máximo con valor inicial cero. En la GPU conserva el orden de las lecturas y actualiza ambas coordenadas sin dividir por el alto del rectángulo. Para el máximo y las lecturas fuera de la textura se consultaron [las operaciones de dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/opcodes_dxil_builtins.cpp#L118).

Antes de cada despacho, Black comprueba las dimensiones y los pasos almacenados en el búfer RAW. El paso por eje debe ser positivo y normal, como máximo 1. La extensión debe estar entre 1 y 16.384 y su producto con el paso no debe superar 12. Se limita el trabajo a 256 lecturas por píxel y 2²⁶ por despacho. El receptor repite el control con los datos que recibe. La prueba `csheap12-window-lab` compara 10.240 resultados con la CPU. `tools/check-dxil-grid` también prueba el rechazo de un límite alterado, un incremento de dos, coordenadas invertidas y un despacho que excede el límite por eje.

La prueba de máscara inicializa la salida antes de cada despacho. El receptor conserva las zonas donde la máscara impide escribir. Para una textura 2D de un nivel con formato RGBA8, R32_FLOAT o RG32_FLOAT, el cliente reutiliza la copia anterior si la carga contigua coincide byte por byte. Vuelve a copiarla a la salida en el orden de comandos aunque la GPU haya escrito allí desde entonces. La prueba alterna contenido repetido y modificado, con cinco cargas de 8192 bytes en total.

La compilación sin `lab` mantiene las opciones individuales para comparar cobertura y detectar regresiones. Al comparar capturas con `tools/check-staged`, la fila `DXIL experimental` evalúa las opciones activadas en conjunto. La aceptación del módulo todavía requiere comprobar las vistas y la ejecución.

`tools/check-dxil-bindings` comprueba si se pueden sustituir los accesos a dos heaps de SM 6.6 por enlaces fijos de Black. Trabaja sin GPU y fuera del traductor. Solo acepta entradas y compiladores locales de confianza. Las capturas, las salidas y los informes son privados.

Preparar el árbol y la biblioteca según [Comparación del compilador de Proton](mac.md#comparación-del-compilador-de-proton). Usar la misma revisión MIT de dxil-spirv y su API C 2.79.0. Instalar Python 3.11+, Rust 1.89+, un compilador C11 y DXC con `-dumpbin`. Poner `spirv-as`, `spirv-dis`, `spirv-opt` y `spirv-val` en PATH. Pueden usarse las herramientas del NDK en `shader-tools` para el sistema anfitrión. La variable DXC permite indicar otro ejecutable.

```sh
tools/check-dxil-bindings "$src" "$build"
python3 -m unittest discover -s tools/tests -p 'test_dxil_bindings.py'
```

Se generan doce entradas con DXC a partir de [csheap.hlsl](../probes/dxil/csheap.hlsl). Se comprueban nueve enlaces previstos y tres rechazos, más trece mutaciones negativas. Siete mutaciones conservan un SPIR-V válido con cambios en registros, acceso o dirección. Las demás prueban formato, truncamiento y procedencia de índices. Para preparar la siguiente prueba Vulkan, añadir `--emit-fixtures "$nuevo_directorio"`. Solo se exportan DXIL y SPIR-V sintéticos y sus metadatos JSON, un juego por entrada aceptada. El directorio debe ser nuevo.

### Muestreo hacia un búfer lineal

El [programa de prueba](../probes/dxil/linear.hlsl) usa una textura 2D, un sampler y una vista de escritura `RWBuffer<float>` en el mismo despacho. Con `guarded-dxil` y `ssbo-dxil` activados, Black traduce la escritura a un búfer de almacenamiento Vulkan. El traductor comprueba que sólo se escriba una vez por invocación, dentro de `x < ancho && y < alto` y en el índice `y * ancho + x`. El grupo y el despacho se limitan a una capa. Antes de ejecutar, Black contrasta el área con la longitud de la vista R32_FLOAT. El shader vuelve a comprobar cada índice contra la longitud del búfer.

`tools/check-display12` comprueba 10.240 valores en cinco despachos por variante. Ejecuta `csheap12-linear-lab` en un proceso y `csheap12-linear-display` y `csheap12-linear-split` con el receptor separado. La última variante separa la carga y el cálculo en dos listas y reemplaza una textura después del tercer despacho. `tools/check-dxil-grid` también comprueba el rechazo de una fila que excede la vista y de una vista estructurada incompatible.

El proceso del juego conserva el búfer DEFAULT y ejecuta el cálculo en Vulkan. Cuando necesita una textura cargada por la CPU, crea la imagen y su vista local y reutiliza la versión hasta que cambian los datos. Las cargas de una lista comparten una página de transferencia. Black sólo vuelve a usar sus rangos al completarse el envío anterior. El seguimiento del primer uso toma como referencia [las transiciones de vkd3d-proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/command.c#L6502-L6518). Black rechaza las lecturas cuando sólo el receptor tiene la versión vigente y las listas que mezclan este cálculo con dibujo en pantalla. En las pruebas, el receptor presenta un cuadro de control separado de 64 × 64. Se verifican sus píxeles y la ausencia de tráfico de texturas y lecturas de imágenes entre procesos.

### Escritura indirecta en un búfer estructurado

Con las mismas dos opciones, el [shader de prueba](../probes/dxil/scatter.hlsl) lee tareas de un `StructuredBuffer` de subida, muestrea una textura y actualiza registros de un `RWStructuredBuffer`. Se contrastaron los [descriptores de vkd3d-proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/resource.c#L6406) y las [operaciones de dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_buffer.cpp#L1641).

La traducción exige un despacho unidimensional, el límite de tareas, la omisión de `0xffffffff` y el mismo índice para leer y escribir en la UAV. Antes de ejecutar, Black verifica los registros activos de la subida y descarta índices fuera de la vista y destinos duplicados. Admite hasta 1.048.576 tareas activas. Usa un bit por destino si el mapa necesita como máximo una palabra por tarea. Para vistas más dispersas, ordena los índices activos. Ambos caminos reutilizan la misma memoria auxiliar.

`tools/check-dxil-scatter --black target/mac-lab/release/black --display tools/mac-lab` compila el HLSL, valida SPIR-V, comprueba cuatro rechazos de traducción y compara 6.368 palabras con el cálculo de CPU. La sonda altera también un resultado esperado y prueba destinos repetidos o fuera de rango, una entrada corta y un despacho con una dimensión adicional.

## Comparación privada

Con la variable `capturas` apuntando a diagnósticos locales de Black y `informes` a un directorio privado, ejecutar en dos revisiones sucesivas con los mismos compiladores y herramientas.

```sh
tools/check-dxil-bindings "$src" "$build" --captures "$capturas" --report "$informes/base.json"
tools/check-dxil-bindings "$src" "$build" --captures "$capturas" --baseline "$informes/base.json" --report "$informes/nuevo.json"
```

La sonda solo cuenta cómputo. Reutiliza la validación de archivos DXIL de Black, verifica su identidad y registra cada resultado individual. Falla ante una muestra ausente o si un enlace aceptado pasa a rechazarse o cambia de contrato, incluidos tamaño de grupo, capacidades y formato propuesto. Se pueden agregar muestras y mejorar la aceptación. El tamaño en palabras del módulo de referencia, el especializado y el optimizado se registra sin exigir igualdad. Los informes nunca se sobrescriben. La opción `--minimum N` comprueba además un mínimo absoluto de aceptados.

## Alcance

La macro privada de la sonda `BLACK_REFERENCE_FIXED` solicita SPIR-V 1.3 con GLSL450 mediante las opciones LEGACY_STRUCTURIZER y VULKAN_MEMORY_MODEL desactivando esta última. La primera ya figura como obsoleta en la biblioteca. Este modo es incompatible con la ejecución de la sonda C. El modo habitual queda intacto.

La especialización exige un SRV RAW de lectura en t1 del espacio 1 y un CBV en b14 del espacio 0. Para cada índice de heap se sigue la carga alineada de una palabra de ese SRV, dirigida por la suma de una componente de la primera fila del CBV y una constante. Se rechazan las procedencias ambiguas, las indirectas adicionales, los índices marcados como no uniformes y varias fuentes para un mismo descriptor. DXC y la lectura independiente del SPIR-V deben dar los mismos enlaces. Se valida para Vulkan 1.1 antes y después de transformar y también tras eliminar código muerto preservando los enlaces.

Todos los descriptores quedan en el conjunto 0. Los enlaces fijos 1 y 144 corresponden al SRV RAW y al CBV. Cada fila de `links` indica el enlace físico de destino, la palabra del CBV y el desplazamiento en bytes. El destino 0 es la textura 2D de lectura, el 128 el sampler opcional y el 160 la textura 2D de escritura. `hypothetical_uav_dxgi` representa una hipótesis offline por número de canales. Se ensayan R32_FLOAT (41), R32G32_FLOAT (16) y R8G8B8A8_UNORM (28). La segunda requiere la capacidad StorageImageExtendedFormats.

El [acceso a recursos de SM 6.6](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_DynamicResources.html) y la [validación de SPIR-V para Vulkan](https://docs.vulkan.org/spec/latest/appendices/spirvenv.html) dejan comprobaciones para el despacho real. Hace falta verificar la firma de raíz, la estabilidad de las vistas, los índices, la alineación, las sumas y límites de las cargas, los recursos de ramas condicionales, los formatos efectivos y el soporte del dispositivo. Esta prueba tampoco demuestra equivalencia de píxeles o duración acotada de los bucles.

## Enlaces físicos de cómputo

La opción `--physical` contrasta dos perfiles de enlaces con el conjunto 0 de Black. Usa la [API C de dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/dxil_spirv_c.h) mediante `BLACK_REFERENCE_PHYSICAL`. Requiere el modo de validación offline y excluye `--guarded` y `--emit-fixtures`. Para comparar con el informe de la sección anterior, ejecutar lo siguiente.

```sh
tools/check-dxil-bindings "$src" "$build" --physical --captures "$capturas" \
  --baseline "$informes/base.json" --report "$informes/fisicos.json"
```

El [adaptador C](../probes/physical_dxil.h) comprueba la etapa y los registros estáticos antes de la conversión. DXC aporta el tipo de vista, las dimensiones y los tamaños que la API de reasignación omite. Se exige que `NumThreads` coincida con `LocalSize` y se valida el SPIR-V con el perfil Vulkan 1.1.

- En el perfil de imágenes, t1 del espacio 1 ocupa el enlace 1 y b14 del espacio 0 ocupa el 144. Cada índice procede de una carga RAW alineada dirigida por una palabra estática de b14 más un desplazamiento inmediato. El compilador genera arreglos temporales en el conjunto 0. El especializador prueba la procedencia otra vez sobre SPIR-V y los sustituye por descriptores individuales, ordenados por clase, palabra y desplazamiento. Reserva el 1 al distribuir SRV desde 0, los samplers empiezan en 128 y las UAV en 160. Se exige un mismo formato propuesto para todas las UAV. Para lectura y escritura se admite un único índice RG32_FLOAT, incluso si el compilador separó las vistas de lectura y escritura.
- En el perfil de búferes, solo se admiten rangos unitarios del espacio 0. Las constantes b0 a b13 van a 144 a 157, las UAV RAW y estructuradas u0 a u7 van a 160 a 167 y sus contadores a 168 a 175. El campo `buffers` registra el enlace, la clase y el tamaño de la constante en vectores de 16 bytes o el paso de la estructura en palabras de cuatro bytes. RAW y contador llevan cero. Se comprueban las declaraciones de los bloques y se exige `Aliased` cuando el compilador usa varias anchuras de acceso para la misma UAV.

El ensayo incluye [dos rutas de muestreo](../probes/dxil/physical.hlsl) y sigue cada una hasta su escritura, además de [lectura de UAV](../probes/dxil/typed.hlsl) y [búferes con contador](../probes/dxil/ssbo.hlsl). Se comprueban 13 positivos, 9 rechazos y 13 mutaciones. Las rutas con operaciones de cuádruplas conservan [DerivativeGroupQuadsNV](https://github.khronos.org/SPIRV-Registry/extensions/NV/SPV_NV_compute_shader_derivatives.html) para mantener la geometría bidimensional del grupo.

Los formatos siguen siendo hipótesis. Estos resultados miden la correspondencia de descriptores. El despacho requeriría comprobar la firma de raíz activa, los descriptores y sus rangos, los accesos fuera de límites, la reconvergencia y las capacidades de la GPU. El adaptador no ejecuta ni exporta los módulos de las capturas.

### Diagnóstico adicional de vistas

Con `--physical --views` se pueden estudiar rechazos que usen una entrada `Texture2D<uint2>` o una salida `RWTexture3D<float2>`. El informe conserva `rejected` y el recuento `fixed`. El campo independiente `view_contract` registra los enlaces cuya procedencia y tipo se pudieron comprobar. Una comparación posterior con `--baseline` detecta la pérdida o el cambio de un contrato.

```sh
tools/check-dxil-bindings "$src" "$build" --physical --views --captures "$capturas" \
  --baseline "$informes/fisicos.json" --report "$informes/vistas.json"
```

El registro `images` indica enlace, dimensión, tipo numérico, número de componentes DXIL, cantidad de instrucciones de escritura y canales extraídos de las lecturas enteras. Las escrituras se cuentan por instrucción estática. La sonda exige coincidencia con SPIR-V antes y después de eliminar código muerto. Se permiten arreglos de palabras de tamaño constante en memoria de grupo y se integran las funciones auxiliares con `spirv-opt` antes de seguir los índices. Los [casos sintéticos](../probes/dxil/views.hlsl) prueban dos contratos, dos rechazos y seis mutaciones de dimensiones, canal, signo o escrituras.

El campo de formato SPIR-V queda en `Unknown` y se conserva la capacidad `StorageImageWriteWithoutFormat`. El diagnóstico no deduce DXGI a partir del número de componentes ni habilita el despacho. Para ejecutar estos shaders haría falta comprobar los [formatos y tipos de las vistas Vulkan](https://docs.vulkan.org/spec/latest/chapters/interfaces.html) reales, el soporte de escritura sin formato y los límites de los accesos a recursos y memoria compartida. Los requisitos de entrada entera y de salida de volumen quedan fuera del perfil de imágenes del backend de cómputo.

## Prueba de píxeles con los PE sintéticos de Black

Hace falta un dispositivo Vulkan 1.1 con cómputo y soporte de escritura en RGBA8, R32_FLOAT y RG32_FLOAT, incluido StorageImageExtendedFormats. En el anfitrión, instalar también `x86_64-w64-mingw32-gcc` y las dependencias de compilación de Black. Usar los mismos `src` y `build` del anfitrión para ambos destinos. La biblioteca dxil-spirv solo participa en la preparación.

```sh
mkdir -p target
tools/build-fixed-compute mac "$src" "$build" target/fixed-mac
target/fixed-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-android
```

En Android ARM64, ejecutar el binario de pruebas con los mismos argumentos que en la Mac. El constructor solo escribe un archivo de salida nuevo. El resultado correcto muestra una prueba aprobada, siete casos de píxeles y cinco rechazos, cada uno con `fixed=false` y `fixed=true`, más dos comparaciones de límites solo con `fixed=true`. Comprobar el recuento, pues un filtro de nombre incorrecto puede terminar con éxito sin ejecutar pruebas.

El constructor genera desde cero los módulos y los PE de [csheap12.c](../probes/csheap12.c) y los incrusta en un ejecutable de pruebas. No acepta capturas. La variante opcional solo se compila para pruebas con entradas generadas y exige que el DXIL del PE coincida byte a byte. En la primera vuelta se usa el traductor de Black. En la segunda se usan SPIR-V y enlaces especializados. Ambas pasan por la misma firma de raíz, resolución en CPU de índices RAW y constantes, validación de vistas y despacho de Vulkan en el conjunto 0.

Cada caso positivo alterna dos texturas de origen y dos de destino en cinco despachos. El PE compara cada uno de los 64 × 32 píxeles por despacho con un patrón calculado en CPU. Exige igualdad exacta para RGBA8 y una tolerancia absoluta de 0,00001 por componente de coma flotante. La prueba incluye muestreo, límites de imagen, grupos tridimensionales y ramas. Los controles negativos requieren el mismo error por alineación, lectura fuera de la vista RAW, índice de recurso, índice de sampler o formato de UAV. La prueba no acredita los formatos ni las condiciones de despacho de otras aplicaciones.

## Accesos con comprobación de límites

`tools/check-dxil-bindings` mantiene la inspección original por defecto. Con `--guarded` exige además el perfil de cómputo sin bucles de [guard_dxil.rs](../probes/guard_dxil.rs) y valida el SPIR-V con las comprobaciones insertadas. Usar informes de referencia distintos para cada perfil. El constructor de la prueba de píxeles activa siempre las comprobaciones. El runtime normal queda fuera de la prueba.

* Cada lectura [RAW de Direct3D](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/ld-raw--sm5---asm-) se comprueba por palabra con `OpArrayLength`. En una carga parcial se conservan los componentes válidos. El resto se redirige a la primera palabra antes de formar el puntero y devuelve cero. Esto presupone el contrato de `raw12`, que exige una vista de tamaño positivo y múltiplo de cuatro.
* Para [Load de una textura](https://learn.microsoft.com/en-us/windows/desktop/direct3dhlsl/dx-graphics-hlsl-to-load) solo se admite el nivel cero sin desplazamiento. Se comprueban ambas coordenadas sin signo, se redirige cada coordenada inválida a cero y, si alguna falla, se devuelven cuatro ceros. El muestreo de nivel explícito conserva las reglas del sampler.
* Cada [escritura tipada](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/store-uav-typed--sm5---asm-) se condiciona al tamaño de la vista de destino. La prueba no requiere habilitar las características opcionales de [robustez de Vulkan](https://docs.vulkan.org/spec/latest/chapters/shaders.html).
* Se descartan todos los bucles y las instrucciones fuera del perfil antes de exportar un módulo. El compilador de referencia, la validación previa y posterior, el reconocimiento de las clases y el control de formatos siguen siendo necesarios.

La prueba adicional [guarded.hlsl](../probes/dxil/guarded.hlsl) usa un `Load4` de una vista de 13 palabras con cuatro, tres, dos y una palabra válidas. El resultado determina la coordenada horizontal de la lectura. La primera fila usa una coordenada vertical negativa. Se despachan 72 × 40 invocaciones para una salida de 64 × 32 y se verifican los 10.240 píxeles de cinco pasadas contra la referencia CPU del PE. Por defecto este caso se ejecuta exclusivamente con el módulo protegido. Otros dos HLSL comprueban el rechazo de un bucle dinámico y del acceso al nivel uno. No se despachan capturas.

## Segundo intento de traducción nativa

La característica de Cargo `guarded-dxil` está desactivada por defecto. Con `--features guarded-dxil` Black intenta primero la traducción habitual. Si falla para cómputo SM 6.6 con acceso directo al heap de recursos y opcionalmente al de samplers, reconstruye el programa a partir del DXIL con el traductor Rust. Si el segundo intento falla, conserva el error original. El invitado y la pantalla deben usar la misma característica. La ruta nativa no carga SPIR-V, metadatos ni bibliotecas de traducción externos.

El segundo intento exige una firma de raíz externa, un SRV RAW en t1 del espacio 1 y una fila de constantes en b14 del espacio 0. Las direcciones se derivan de la primera palabra de esa fila y un desplazamiento fijo alineado. Se exige una lectura entera RAW de dos a cuatro palabras consecutivas, una textura 2D de lectura, un sampler cuando esté declarado su heap y una textura 2D con escritura efectiva. Cada palabra se lee como entero con límites independientes. Se mantienen los controles de coordenadas, uniformidad y flujo sin bucles. La firma se comprueba al crear la canalización. Antes de cada despacho se exigen vistas válidas para todos los enlaces, incluso los de ramas que podrían omitirse. Un formato real de UAV distinto del tipo de imagen generado impide el despacho.

Para comparar ambas traducciones con los PE propios se puede usar el siguiente ensayo.

```sh
tools/build-fixed-compute mac "$src" "$build" target/fixed-guarded-mac --guarded-dxil
target/fixed-guarded-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-guarded-android --guarded-dxil
```

Se esperan nueve pruebas de píxeles y ocho negativas por ruta. Las dos nuevas entradas comparan también grupo, formato y enlaces nativos con la referencia y exigen el rechazo de una firma incorporada. `cs_conditional` usa las dimensiones del UAV y datos RAW para decidir si se llega a la carga de descriptores. Comprueba el muestreo de nivel explícito, el uso como dato de una lectura escalar y la selección de canales. Sus controles negativos cubren un índice de sampler inválido, un formato de salida incompatible y una firma sin permiso de acceso directo al heap de samplers. En este último caso el PE devuelve 4 al fallar la creación de la canalización.

## Operaciones de subgrupo en cómputo

La característica opcional de Cargo `wave-dxil` admite el bit WaveOps de SFI0 para cómputo DXIL 6.0 a 6.6. Solo se combina con acceso directo a heaps en 6.6. El traductor verifica además el bit 19 de los metadatos de entrada, la firma de cada operación, el código de operación y su uso efectivo. Rechaza firmas de raíz incorporadas, tamaño de wave explícito, operaciones de quad, operaciones de wave después de una rama y máscaras con otras características pendientes. No modifica las capacidades anunciadas a la aplicación.

Black emite SPIR-V 1.3 para estos programas. Al crear la canalización se exige Vulkan 1.1, subgrupos de 4 a 128 invocaciones para cómputo y las [capacidades de subgrupo](https://docs.vulkan.org/refpages/latest/refpages/source/VkPhysicalDeviceSubgroupProperties.html) usadas. Se admiten el índice y el ancho, la primera invocación activa, votación y máscara, conteo y prefijo de bits, lectura de otra invocación en entero o flotante de 32 bits, reducciones de suma, producto, mínimo y máximo y prefijos de suma y producto, tanto enteros como flotantes de 32 bits. Una [lectura de una invocación inactiva](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/wavereadlaneat) o fuera del subgrupo se redirige a la propia invocación antes del intercambio.

```sh
tools/build-fixed-compute mac "$src" "$build" target/fixed-wave-mac --guarded-dxil --wave-dxil
target/fixed-wave-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-wave-android --guarded-dxil --wave-dxil
```

Los [casos de subgrupo](../probes/dxil/wave.hlsl) añaden tres resultados nativos a los 34 de la prueba protegida. Dos PE verifican píxeles con enlaces estáticos y heaps directos. El tercero exige el rechazo de un índice de descriptor inválido. Se verifican también rechazos por máscara incoherente, tamaño fijo, divergencia y quad. El ensayo necesita soporte BASIC, VOTE, ARITHMETIC, BALLOT y SHUFFLE. Los módulos de subgrupo se generan exclusivamente con el traductor de Black.

Se consultaron las [constantes DXIL de DXC](https://github.com/microsoft/DirectXShaderCompiler/blob/v1.8.2505/include/dxc/DXIL/DxilConstants.h), [las operaciones de dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_waveops.cpp) y [la comprobación del adaptador de vkd3d-proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/device.c#L9801-L9822).

## Lectura de una UAV RG32_FLOAT

La característica opcional de Cargo `typed-dxil` admite en cómputo 6.6 la combinación de acceso directo a recursos y [TypedUAVLoadAdditionalFormats](https://learn.microsoft.com/en-us/windows/win32/direct3d12/typed-unordered-access-view-loads) (`0x02000800`). El bit 11 de SFI0 exige el bit 13 correspondiente de los metadatos de entrada. Este perfil requiere una lectura y una escritura de una sola UAV 2D de dos componentes flotantes, además del SRV RAW, b14 y una textura 2D de lectura de uno o cuatro componentes. Comprueba la firma externa y exige una vista R32G32_FLOAT efectiva antes del despacho. No habilita otros formatos ni anuncia soporte general de cargas tipadas.

La lectura se ejecuta dentro de una rama que exige ambas coordenadas dentro de la imagen. Fuera de rango devuelve cero sin leer otro píxel. Las cargas y escrituras que usan la misma dirección de descriptor comparten un enlace solo si coinciden clase y propiedades. El backend incluye las lecturas en las [dependencias de memoria](https://docs.vulkan.org/refpages/latest/refpages/source/VkAccessFlagBits.html) de la imagen y las barreras UAV. Como en D3D12, la aplicación debe evitar conflictos de acceso entre hilos.

```sh
tools/build-fixed-compute mac "$src" "$build" target/fixed-typed-mac --guarded-dxil --wave-dxil --typed-dxil
target/fixed-typed-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-typed-android --guarded-dxil --wave-dxil --typed-dxil
```

La opción añade tres resultados nativos, para un total de 40 con las tres opciones. La [prueba de lectura](../probes/dxil/typed.hlsl) ejecuta dos despachos de 72 × 40 con barrera UAV por pasada. El PE comprueba las dos componentes de cada píxel de cinco imágenes de 64 × 32 frente a un cálculo independiente en CPU. Se prueban direcciones negativas, invocaciones fuera de la imagen, ramas con salidas compartidas y varios usos de un mismo descriptor. Los controles negativos comprueban máscara, ancho de vista, descriptores incompatibles, índice y formato efectivo de salida.

## Ensayo aislado de búferes con escritura y contador

`tools/check-dxil-ssbo` genera dos módulos SM 6.6 desde el [HLSL propio](../probes/dxil/ssbo.hlsl), compila las pruebas Rust del traductor con `rustc --test`, valida el resultado positivo con `spirv-val` para Vulkan 1.0 y lo ejecuta en MoltenVK. La opción `--android-out target/ssbo-test` produce un ejecutable arm64 para Android en una ruta nueva. Incluye únicamente el módulo sintético positivo. No acepta programas externos ni instala archivos en el dispositivo. Usa `DXC` o `dxc` en la ruta, `ANDROID_HOME`, `ANDROID_NDK_HOME` y opcionalmente `SPIRV_VAL`, `BLACK_MOLTENVK_DIR` y `BLACK_VULKAN_HEADERS`.

El ensayo requiere cinco descriptores de almacenamiento y memoria visible y coherente para la CPU. Usa cuatro UAV en el espacio cero, con un quinto enlace independiente para el contador de 32 bits. Los enlaces 160–167 representan u0–u7 y 168–175 sus posibles contadores. El compilador experimental y el backend de cómputo local comparten este convenio. Se comprueba la longitud efectiva del descriptor antes de acceder a cada palabra y el índice de estructura antes de multiplicarlo por el tamaño del registro. Las [escrituras RAW](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/store-raw--sm5---asm-) conservan las componentes válidas al cruzar el borde. Las atómicas usan alcance de dispositivo y orden relajado. El [incremento del contador](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/imm-atomic-alloc--sm5---asm-) devuelve el valor anterior.

La [prueba Vulkan](../probes/ssbo_compute.c) verifica 256 identificadores únicos, su correspondencia con 256 eventos en orden arbitrario, mínimos y máximos sin signo, 190 registros de 96 bytes y cada palabra de relleno. Comprueba cargas fuera de límites, escrituras parciales, índices que desbordarían la multiplicación y una suma atómica fuera del descriptor. Se exige el rechazo de una operación atómica sin soporte. La compilación predeterminada rechaza ambos módulos.

### Despacho local con Direct3D 12

La opción `ssbo-dxil` admite DXIL 6.6 con tablas de vistas RAW o estructuradas y constantes estáticas. En el perfil de escritura se admiten [contadores D3D12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/uav-counters). El perfil con lectura y escritura admite hasta ocho vistas SRV y UAV en total, al menos una salida y ningún contador. El traductor conserva el registro y el espacio de cada vista al asignar los enlaces Vulkan. Las SRV llevan la decoración `NonWritable`. Se contrastaron las cargas con la [implementación de dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_buffer.cpp#L1831-L1862).

Antes de cambiar el estado de los recursos se comprueban la tabla activa, las generaciones, los tamaños de estructura, el estado y los límites Vulkan. Dos lecturas pueden solaparse. Se rechazan los solapamientos con escrituras y el uso de un mismo recurso como SRV y UAV en un despacho. Se enlazan intervalos de la memoria original de la GPU, con una transición por asignación que la requiera. Los conjuntos de descriptores se reutilizan dentro de un mismo lote. La ruta excluye direcciones raíz para SRV y UAV, imágenes combinadas con estos búferes, operaciones de subgrupo, índices dinámicos de descriptores y envío al proceso de presentación remoto.

```sh
tools/mac-build --ssbo
tools/check-dxil-ssbo --black target/ssbo/release/black
tools/android-build --ssbo
tools/check-dxil-ssbo --pe-out target/ssbo/ssbo12.exe
tools/check-dxil-ssbo --views --black target/ssbo/release/black
tools/check-dxil-ssbo --views --pe-out target/ssbo/views12.exe
```

La [prueba x64](../probes/ssbo12.c) requiere DXC y MinGW-w64. El caso positivo crea cuatro UAV y un contador, sube los datos, ejecuta cuatro grupos de 64 hilos y compara las 40.960 palabras tras la copia de vuelta. Debe retornar `0xcb120100`. El control de copia retorna `0xcb120000`. En Mac se comprueban además cuatro rechazos por desplazamiento del contador, contador ausente, tamaño de estructura y estado incorrecto. Para Android se generan el mismo caso positivo y el binario `target/ssbo/aarch64-linux-android/release/black` sin instalar nada.

Se contrastaron los operandos con [DXC](https://github.com/microsoft/DirectXShaderCompiler/blob/v1.8.2505/include/dxc/DXIL/DxilConstants.h) y el alcance de las atómicas con [dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_buffer.cpp#L1947-L2147).

En el perfil `lab`, las listas de cómputo que sólo operan sobre búferes se ejecutan en la GPU del proceso que ya posee esas asignaciones. Las barreras UAV globales se aplican también al inicio del siguiente lote de imágenes. Una lista que combine esta ruta con comandos de presentación se rechaza antes de ejecutar. Las dos listas pueden compartir cola y reutilizar el mismo asignador después de la señal de finalización.

`--views` valida con DXC y SPIRV-Tools dos mapas de registros y comprueba que el traductor rechace tres combinaciones incompatibles. La [prueba x64 de vistas](../probes/ssbo_views12.c) combina cinco lecturas y dos escrituras con constantes en b14 y b0. Distingue t1 del espacio cero de t1 del espacio uno. Ejecuta dos grupos de 32 hilos y compara las 57.344 palabras de los siete búferes con la referencia de CPU, incluido el relleno. El resultado esperado es `0xcb140040`.

`tools/check-display12` ejecuta `ssbo12-lab`, `ssbo12-group-lab` y `ssbo12-views-lab` en dos procesos. Comprueba los valores y las zonas de relleno, la presentación de control de 64 × 64 y que no se suban texturas ni se lean imágenes del receptor. Verifica también el rechazo de un contador ausente, estados y tamaños de estructura incompatibles y una lista mixta.

### Reconvergencia máxima en ramas anidadas

`tools/check-dxil-ssbo --maximal` exige un validador que entienda [SPV_KHR_maximal_reconvergence](https://github.khronos.org/SPIRV-Registry/extensions/KHR/SPV_KHR_maximal_reconvergence.html). Se probó con SPIRV-Tools 2026.2. Si el validador del NDK es anterior, se puede elegir otro con `SPIRV_VAL`. La opción `--android-out` genera la misma prueba autocontenida para Android.

La sonda comprueba [VK_KHR_shader_maximal_reconvergence](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_shader_maximal_reconvergence.html), el indicador de soporte del dispositivo y las operaciones de subgrupo necesarias antes de crear el dispositivo lógico. Habilita explícitamente la extensión y la característica. El traductor de prueba añade el modo `MaximallyReconvergesKHR` al punto de entrada del módulo SPIR-V 1.3. El traductor normal mantiene el rechazo de las operaciones de subgrupo fuera del bloque inicial.

Tres búferes de constantes controlan qué hilos entran en una rama y cuáles reservan espacio. El primer hilo activo de cada subgrupo hace una suma atómica y comparte el valor anterior tras la rama. Cada hilo elegido añade su rango de prefijo e inserta un evento. La CPU verifica los 151 identificadores resultantes, la posición relativa de los hilos de cada reserva, extremos, contadores y relleno sin exigir un tamaño fijo de subgrupo ni un orden entre reservas.

### Memoria compartida de grupo en cómputo DXIL

El perfil opcional `ssbo-dxil` traduce variables `groupshared` de 32 bits en D3D12. Para validar la traducción con SPIR-V y ejecutar el PE x64 sintético sobre MoltenVK se usa

```sh
tools/mac-build --ssbo
tools/check-dxil-ssbo --group --black target/ssbo/release/black
```

`--group` solo valida el módulo y tres rechazos. Con `--group --pe-out ruta.exe` también escribe el PE para otro equipo con el mismo perfil. El PE espera `0xcb130100`. Cuatro grupos de 64 hilos intercambian palabras y flotantes. La CPU verifica las 1024 palabras de salida y las otras 39936 de los búferes. El caso incluye accesos fuera de rango intencionales para verificar las protecciones de Black.

Se admiten hasta 16 escalares o vectores unidimensionales de `i32` o `float` en el espacio de direcciones 3 de LLVM, con un máximo agregado de 16 KiB. La memoria debe ser externa o tener inicializador indefinido. Black la limpia cooperativamente al inicio de cada grupo. El traductor exige alineación de cuatro bytes, rechaza índices constantes inválidos y protege cada acceso dinámico. Una lectura fuera de rango devuelve cero y una escritura se descarta. Las atómicas sobre esta memoria y los accesos volátiles quedan fuera del perfil.

Las máscaras 8 y 9 de `dx.op.barrier` conservan el alcance de grupo y la semántica de adquisición y liberación de [dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_compute.cpp#L32-L79). Para sincronizar hilos, el bloque debe dominar la única salida del grafo acíclico. La sonda rechaza una barrera divergente, una de dispositivo y un grupo que supera el presupuesto de memoria.

### Intercambios de cuatro hilos SM 6.6 en el perfil protegido

Esta ruta sólo se intenta al fallar la traducción habitual, con `guarded-dxil,wave-dxil,ssbo-dxil` habilitados y la máscara SFI0 `0x06004000`. En una Mac preparada para las sondas Vulkan, con `DXC`, `SPIRV_VAL`, `BLACK_MOLTENVK_DIR` y `BLACK_VULKAN_HEADERS` definidos, se puede probar con

```sh
cargo build --locked --features guarded-dxil,wave-dxil,ssbo-dxil --bin black
tools/check-dxil-quad --black target/debug/black
```

La sonda genera DXIL propio. Valida tres módulos con `spirv-val` para Vulkan 1.0 y comprueba cinco rechazos del traductor. Con `--black`, los PE x64 prueban grupos de 8×8, 6×4 y 8×1 hilos, tres texturas de entrada, un sampler, el búfer RAW, b14 y una salida. Cada PE compara 10240 píxeles con una referencia en CPU. También se prueban índices de textura y sampler inválidos y una dirección RAW desalineada. `--pe-out directorio` exporta sólo los tres casos positivos.

El traductor aplica la [distribución de hilos de DirectX](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_Derivatives.html) y las [direcciones de QuadOp de dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_waveops.cpp#L1237-L1277). Cada hilo intercambia un valor i32 o float con su vecino horizontal, vertical o diagonal mediante memoria de grupo. Dos matrices alternas consumen ocho bytes por hilo dentro del límite agregado de 16 KiB. Cada operación añade una barrera y debe dominar el único retorno. El orden de los intercambios es común a todos los hilos, incluso si hubo ramas previas que ya convergieron. El módulo resultante no necesita capacidades de subgrupo.

Se mantienen los controles de raíces, alineación, tamaño de la vista RAW e índices de heap. Se admiten de una a cuatro texturas 2D de entrada de flotantes con uno o cuatro componentes, un sampler y una sola imagen de salida. Se rechazan bucles, intercambios en caminos divergentes, raíces incrustadas y combinaciones con instrucciones de subgrupo que dependan del orden físico de los hilos.
