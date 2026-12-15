# Prueba de DXIL en Direct3D 12

Las variantes `raw12-fold` y `raw12-fold-lab` resuelven textura y sampler en dos heaps de SM 6.6, toman una muestra y bifurcan el cálculo de dos canales. Cada una comprueba 4.096 píxeles en cuatro franjas con dos texturas y dos modos de direccionamiento. `tools/check-shaders` valida los dos valores combinados por `OpPhi` y exige el rechazo de `raw_conditional`, que resuelve los recursos dentro de la rama.

`tools/build-probe angles66 angles66-lab` compila las variantes de lectura directa y de presentación de `angles_ps`. El shader evalúa tangente, arco seno, arco coseno y las tres funciones hiperbólicas en el intervalo [−0,5, 0,5]. El ejecutable x64 contrasta sus resultados con series polinómicas y `tools/check-display12` vuelve a comparar los tres cuadros contra las funciones de la biblioteca matemática de Python. Las dos pruebas admiten una unidad de error por componente RGB de ocho bits y exigen alfa exacto.

`tools/build-probe` compila el mismo programa x64 de `probes/triangle12.c` en varias variantes. `target/triangle12.exe` usa DXBC 5.0 y `target/triangle66.exe` usa los shaders propios de `triangle.hlsl` compilados para `vs_6_6` y `ps_6_6`. Ambos comprueban 36.864 píxeles en tres pasadas y deben devolver `0x9000`.

`tools/check-shaders` comprueba las firmas de entrada y salida, enlaza las etapas, valida los módulos SPIR-V para Vulkan 1.0 y prueba el rechazo de contenedores dañados, interpolación plana e intrínsecos sin implementar. La variante adicional `swizzle` usa resta y división con canales reordenados. Para medir únicamente la traducción y el enlace del par de shaders, ejecutar `BLACK_BENCHMARK_SHADERS=1 tools/check-shaders`. Se informa la mediana de once muestras de 2.000 pares cada una en el host.

`fixtures.json` guarda en Base64 la salida de Microsoft DXC 1.7.0.4081 para este HLSL. Son programas de prueba sin firma de publicación de Windows. La compilación de Black y del PE funciona sin DXC. Para renovar las muestras con una instalación de DXC, ejecutar desde la raíz del proyecto

```sh
DXC=/ruta/a/dxc python3 -I probes/dxil/generate.py target/dxil --compile
tools/check-shaders
tools/build-probe
```

Las pruebas de cómputo de laboratorio comparten `lab12.h`. Al añadir otro módulo a `lab_compute`, mantené el nombre de la cabecera. `tools/build-probe` usa `--bundle-lab` para que el conjunto de nombres visibles en la ruta de inclusión no cambie y las pruebas independientes puedan reutilizarse. La generación manual también escribe las cabeceras individuales.

La prueba de búferes constantes enlaza dos programas adicionales. `shifted` (`vs_6_0`) usa `createHandle`, suma `b3[2]` a la posición y multiplica el color por `b1[0]`. `tinted` (`ps_6_6`) usa `createHandleFromBinding` y `annotateHandle` para multiplicar el color por `b0[0]`. Se comprueban el tamaño, el descriptor y el índice de cada lectura en el SPIR-V emitido. Estos dos programas se validan con `tools/check-shaders`.

`screen66` usa la posición del fragmento y el canal azul interpolado en la franja central de la prueba. Contrasta las coordenadas de centro de píxel con el valor esperado en una imagen de 128 × 96. El enlace reserva `FragCoord` para `SV_Position` sin consumir un atributo de color. Los programas `screen` y `project` se compilan con `-all_resources_bound`. La traducción admite esa marca de 64 bits y mantiene la validación de los recursos. `project` comprueba además la lectura de una matriz de cuatro vectores desde `b0`.

`cutout66` añade un descarte condicional al mismo dibujo. Por debajo del umbral de 48 en la coordenada Y del fragmento, la zona central debe conservar el negro del fondo. El resto debe coincidir con `screen66`. Se validan las tres pasadas con cambios en los colores de los vértices. El shader `translated` lee un búfer de 24 bytes con un `float4` y un `float2` en dos filas. El traductor redondea el tamaño de la reserva de Vulkan y conserva el límite original al extraer los componentes.

`select66` comprueba la selección condicional en las dos etapas de la franja central. El shader de vértices elige el rojo de cada vértice antes de la interpolación. El de píxeles combina comparaciones de las coordenadas con AND, OR y XOR, y elige entre dos condiciones o dos valores de color. El PE calcula los tres canales de referencia para los 36.864 píxeles de las tres pasadas. `tools/check-shaders` verifica que ambos programas declaren un único tipo booleano en SPIR-V. La selección admite predicados escalares `i1` y dos alternativas del mismo tipo, `i1` o `float`.

`cast66` combina un vertex shader que convierte valores con y sin signo con un pixel shader de cuatro bloques. El primero extrae el exponente y cambia el signo de un canal reinterpretando sus bits. El segundo calcula colores diferentes a cada lado de X = 64 y reúne los canales mediante tres instrucciones `OpPhi`. La prueba verifica 36.864 píxeles con una referencia de CPU. Se puede ejecutar con `tools/build-probe cast66` y `target/mac/release/black target/cast66.exe` después de compilar Black para la Mac.

La traducción de DXIL admite selecciones estructuradas hacia delante de hasta 64 bloques, con un único retorno final y valores `phi` escalares de tipo `float`, `i32` o `i1`. Cada rama debe producir sus propios operandos o usar valores disponibles en todos los caminos de entrada. `tools/check-shaders` valida también una selección con descarte dentro de una rama y otra que combina enteros. Comprueba que se rechace un shader con bucle.

La ruta de DXIL cubre entradas y salidas de coma flotante de 32 bits, constantes, aritmética básica, conversiones entre enteros y flotantes de 32 bits y operaciones de bits. Las lecturas de `cbufferLoadLegacy.f32` admiten índices constantes de vectores `float4` en registros `b0` a `b13`. Cada registro se identifica junto con su espacio y su etapa. Cada búfer tiene de 1 a 4096 filas y la última puede estar incompleta, con componentes de 32 bits. Se rechazan los índices dinámicos, las matrices de descriptores y las lecturas fuera del búfer. Se admite el descarte de fragmentos en función de una comparación ordenada entre números de coma flotante. El muestreo implícito en la etapa de píxeles admite texturas 2D de cuatro componentes flotantes y samplers normales, sin desplazamiento ni límite de nivel explícito. Siguen pendientes otros recursos, los bucles y los saltos no estructurados, las operaciones de subgrupo, las etapas de cómputo y el resto de instrucciones de Shader Model 6.6. Esta prueba no cambia la capacidad declarada por `CheckFeatureSupport`.

`indexed66` usa `indexed_vs` y `sample_ps` para dibujar dos mitades con tablas separadas y un búfer de ocho filas. Hay tres caminos al mismo bloque de DXIL. NaN e infinito seleccionan la fila 3, y un entero finito selecciona la 1 o la 7 después de aplicar un mínimo y un máximo. La traducción genera una convergencia por cada selección de Vulkan y conserva los valores de entrada de cada rama. Una segunda lectura con índice 20 o −20 debe devolver cero. Las coordenadas resultantes se verifican leyendo los 4096 píxeles de la imagen.

### Direcciones en bytes y generación de vértices

`raw.hlsl` y `raw12.c` dibujan cuatro franjas mediante un triángulo generado sin atributos. Se alterna StartVertexLocation entre 0 y 1 y se comprueba que [SV_VertexID](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm#VertexID) empieza en cero. El shader de píxeles lee cuatro floats desde t1 en el espacio 1, con el desplazamiento indicado por dos constantes en b14. Las variantes `raw12` y `raw12-root` usan una tabla de descriptores y una dirección raíz respectivamente. Ambas deben devolver 0xd1121000. `tools/check-display12` compara también los 4096 píxeles del receptor en `raw12-lab`. Con una muestra y triángulos, [MultisampleEnable](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_rasterizer_desc) no modifica el resultado.

La ruta RAW actual admite vistas de solo lectura en memoria de subida. Una vista explícita respeta el primer elemento y la cantidad de palabras. Los componentes fuera de la vista devuelven cero. El envío al receptor de laboratorio está limitado por el tamaño del lote de 8 MiB. No se admiten bases negativas con SV_VertexID y flujos de atributos.

`gradients66` usa un plano de pendientes 1 en X y 2 en Y. La franja central debe coincidir con `screen66` después de aplicar las cuatro derivadas finas y gruesas. El ejecutable verifica tres cuadros de 128 × 96, incluidos el canal alfa y las franjas de control.
