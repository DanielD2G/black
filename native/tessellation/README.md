# Compilación de DXIL y DXBC en Black

Black enlaza dxil-spirv de forma estática en Mac y Android ARM64. La interfaz `black_dxil_compile` recibe contenedores DXC de confianza de píxel, vértice, geometría, hull, dominio y cómputo. Devuelve SPIR-V con entrada `main` y los enlaces del conjunto 0. El campo `count` vale `UINT32_MAX` para rangos sin límite. El campo `heap` distingue los accesos directos de Shader Model 6.6. La interfaz anterior `black_tess_compile` conserva las restricciones de teselación de las pruebas originales.

## Fuentes y licencias

Los 91 archivos de `upstream.sha256` provienen de [dxil-spirv en 34f0ff8](https://github.com/HansKristian-Work/dxil-spirv/tree/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c) y de su submódulo [SPIRV-Headers en c63848e](https://github.com/KhronosGroup/SPIRV-Headers/tree/c63848ecf2200425511319fd8bf2c17b751e501e). Los 97 archivos de `dxbc-spirv.sha256` provienen de [dxbc-spirv en d82d9ea](https://github.com/doitsujin/dxbc-spirv/tree/d82d9eaa6cab5c7277a6839f328e1b4d2f146894), la revisión que ese mismo dxil-spirv usa como submódulo. Faltan ahí Shader Model 1 a 3, la salida directa a SPIR-V y los volcados de texto. Se conservan los encabezados de autoría y se normalizan espacios y finales de línea. `select_sources.py` verifica ambas listas y genera la selección de operaciones en el directorio de compilación. El APK incluye los avisos de `licenses/`.

## DXBC

Direct3D 12 prueba primero el compilador de DXBC propio de Black. Este conversor recibe solo los shaders que aquel rechaza, por ejemplo Shader Model 5.1, espacios de registro y rangos sin límite. `BLACK_LAB_DIR` desactiva el respaldo en la compilación de laboratorio. `select_sources.py` cambia dos cosas en las copias generadas:

- `converter.cpp` conserva SPIR-V 1.3 y el modelo de memoria GLSL450, los únicos que aceptan los pases de Black.
- `tokens.cpp` lee los constant buffers por filas de 16 bytes, porque el dispositivo no habilita `scalarBlockLayout`, y trata los tipos `min16` como de 32 bits.

La medición del 22/12/2026 en una Mac M3 Pro comparó `52445f76` con `753fe18a`.

| Medida | Antes | Después |
| --- | --- | --- |
| `Black.apk` | 13.243.255 bytes | 15.012.727 bytes (+13,4 %) |
| `libblack.so` | 12.937.272 bytes | 14.690.328 bytes (+13,6 %) |
| Pruebas de vkd3d-proton que pasan | 78 | 120 |

`tools/bench-dxil` tradujo los 714 shaders DXBC de esas pruebas. En los 570 que solo acepta el conversor, la mediana fue de 71 µs y el peor caso de 0,71 ms. Ninguno supera 7 KB, así que un juego puede tener casos más lentos. El resultado entra en la caché de shaders, cuya clave incluye el hash de `libblack_tess.a`. Una segunda pasada no escribió entradas nuevas. Los 165 módulos del compilador propio y los 154 de DXIL que ya se aceptaban salieron idénticos, comparados con los dos binarios y una caché vacía para cada uno.

## Pruebas

Cargo usa CMake 3.24 o posterior, Ninja y Python 3. Para compilar cada destino por separado y validar la entrada, la etapa y los enlaces de los shaders propios en la Mac se puede ejecutar lo siguiente desde la raíz.

```sh
tools/build-tessellation mac
tools/build-tessellation android
DXC=/ruta/a/dxc SPIRV_VAL=/ruta/a/spirv-val python3 native/tessellation/tests/stages.py
```

La validación del módulo no comprueba las funciones disponibles en la GPU ni los píxeles. `tools/check-dxil-tessellation --black RUTA` comprueba además 4.096 píxeles de una sonda x64.
