# Compilación de teselación DXIL en Black

La entrada es un par de shaders de control y evaluación de un ejecutable local de confianza. El compilador enlazado estáticamente selecciona operaciones de DXIL y produce SPIR-V 1.3. La ruta nativa usa Vulkan 1.1, topología de parches y el número de puntos de control que declara el programa. Una pareja diferente produce una entrada distinta en la caché de programas. El dispositivo debe ofrecer `tessellationShader`.

## Fuentes y licencias

La selección de 88 archivos proviene de [dxil-spirv en 34f0ff8](https://github.com/HansKristian-Work/dxil-spirv/tree/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c) y de su submódulo [SPIRV-Headers en c63848e](https://github.com/KhronosGroup/SPIRV-Headers/tree/c63848ecf2200425511319fd8bf2c17b751e501e). Se cotejaron los 84 archivos del repositorio principal y los cuatro del submódulo con los archivos de esas revisiones. El contenido en `dxil-spirv/` conserva los encabezados de autoría y normaliza los espacios y finales de línea. `upstream.sha256` verifica la selección normalizada. Los avisos de licencia están en `licenses/` y se incluyen en los recursos del APK.

`select_sources.py` recorta la tabla de operaciones, el decodificador y la preparación del flujo de control durante la compilación. Los archivos derivados se escriben en el directorio de salida. `black_tess.cpp` valida el contenedor y las propiedades del programa, rechaza recursos y extensiones fuera del perfil y devuelve palabras SPIR-V por la ABI de `black_tess.h`. El traductor de Black comprueba las firmas, los factores del triángulo, la topología y los tamaños antes de crear la variante en Vulkan. Se consultó la [selección de estados de VKD3D-Proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/state.c).

## Construcción y prueba

Desde la raíz, con CMake 3.24 o posterior, Ninja, Python 3, las herramientas de Xcode y el NDK del proyecto, se pueden construir los dos archivos estáticos. Las herramientas de Black también realizan este paso al compilar cada destino. La compilación directa con Cargo sin `BLACK_TESS_DIR` mantiene la ruta de rechazo explícito.

```sh
tools/build-tessellation mac
tools/build-tessellation android
tools/mac-build --lab
DXC=/ruta/a/dxc SPIRV_VAL=/ruta/a/spirv-val tools/check-dxil-tessellation --black target/mac-lab/release/black
```

El control genera los cuatro shaders desde HLSL, valida cada etapa intermedia con `spirv-val`, verifica el rechazo de recursos y etapas incorrectas y ejecuta un PE x64. El PE curva un borde del triángulo desde el shader de evaluación, vuelve a dibujar triángulos convencionales y contrasta 4.096 píxeles tras leer la imagen. Los casos de recursos comprueban los errores previstos.

Este perfil cubre enlaces de posición, dominio triangular y factores ordinarios. Quedan pendientes enlaces arbitrarios entre etapas, recursos HS/DS y el protocolo de pantalla separada. La aceptación del estado fijo de un juego no valida sus shaders. Las entradas de diagnóstico se guardan en el área privada de Black.
