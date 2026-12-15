# Qué falta en Black

El corte del 14 de diciembre de 2026 corresponde a la primera publicación de Black bajo licencia MIT. Se validó en una Mac M3 Pro sin iniciar Steam, juegos ni dispositivos. Las tres referencias son fuentes de comportamiento y pruebas. Black ejecuta PE x64 con su propio traductor ARM64 y sus servicios de Windows.

**[Descargar el inventario](black-inventory.zip)**. Descomprimir y abrir `index.html` para explorar las 16 tablas sin red. En **Subsistemas**, filtrar por prioridad **P0**. En **Parches de Proton**, seleccionar **Cobertura de Black** para consultar la conducta, los archivos de evidencia y el trabajo pendiente. Abrir una fila con clic o Enter. El botón de descarga exporta todas las coincidencias del filtro.

## Resultados en la Mac

| Evidencia | Referencia histórica `a09b01f` | Primera publicación | Alcance |
| --- | ---: | ---: | --- |
| Formas x64 rechazadas en el filtro de usuario de FEX | 57 | 2 | El filtro deja fuera EVEX y las formas sin correspondencia por nombre. |
| Muestras aceptadas por el emisor o la VM | 7.181 | 7.547 | La selección puede conducir a la entrega de una excepción. |
| Pruebas ASM x64 de FEX con resultado exacto | 472 | 2.236 | La referencia contiene 2.291 programas x64. |
| Contratos presentes en el esquema de Wine | 204 | 204 | La presencia de un contrato no acredita todas las funciones del módulo. |
| Declaraciones x64 de Wine observadas en pruebas positivas | 512 | 702 | Se comprueba al menos una resolución en una prueba con el resultado previsto. |
| Resoluciones por módulo, operación, tipo de prueba y programa | 10.837 | 11.560 | Una operación puede aparecer en varios programas. |

El comparador no detectó pérdidas de codificaciones, contratos, pruebas ASM aprobadas ni resoluciones. Las [mediciones en ARM64](../mac.md#validación-del-inventario-en-arm64) separan tiempo de ejecución, presión de caché y trabajo paralelo. La compilación cruzada para Android se realizó en la Mac. Las pruebas posteriores en [la Legion](../legion.md) se registran por separado.

## Decisiones y prioridades

El [registro de 66 subsistemas](subsystems.tsv) separa el alcance de la implementación, las pruebas y los límites. Las cinco áreas previamente sin implementación tienen ahora una primera ruta funcional. Se comprobaron procesos secundarios, DirectSound y XAudio2, lectura de audio y vídeo sin compresión, un subconjunto de OpenGL y Vulkan del invitado, y DirectDraw y Direct3D 9. Ningún subsistema completo se da por cerrado en este corte.

| Referencia | Parcial | Por verificar | Fuera del alcance directo |
| --- | ---: | ---: | ---: |
| FEX | 11 | 1 | 2 |
| Wine | 35 | 1 | 0 |
| Integraciones de Proton | 13 | 1 | 2 |
| **Total** | **59** | **3** | **4** |

Los cuatro grupos fuera de alcance cubren el entorno Linux de FEX, otros formatos como WOW64 y ARM64EC, el lanzador y los prefijos de Proton, y los controladores y el empaquetado de escritorio. Un parche de esos entornos puede contener comportamiento Win32 aplicable. Por eso se revisó cada parche por separado. Hay 30 áreas P0, 28 P1 y 4 P2. El tamaño de las tareas varía demasiado para deducir un porcentaje de compatibilidad global.

| Prioridad P0 | Próxima comprobación |
| --- | --- |
| Memoria y paralelismo | Extender las pruebas de alias a escritores concurrentes y revisar el orden de memoria. Los accesos atómicos desalineados mantienen un único escritor. |
| CPU y excepciones | Distinguir lectura y escritura en los fallos de datos. Comparar bits, redondeo, excepciones y estado tras reanudar. |
| DLL, ABI y servicios de Windows | Verificar llamadas, errores y efectos en memoria por contrato. Comprobar el límite de trabajadores activos por puerto IOCP y la entrega de E/S pendiente. |
| Gráficos, presentación, entrada y audio | Comprobar píxeles y dependencias entre colas, eventos de mando y continuidad de audio. Medir por separado cada ruta. |

## FEX y CPU

- `cpu` enumera las 4.690 formas que iced-x86 1.22 considera instrucciones de modo 64. La prueba decodificó 24.138 muestras y consultó la selección de la VM o el emisor real. Las columnas terminadas en `_hex` guardan cada muestra separada por un espacio. Las instrucciones sintéticas no se ejecutan.
- El emisor aceptó todas las muestras de 2.081 formas. Otras 39 pasan por la VM y 46 son condicionales. Se aceptaron 7.388 muestras en el emisor y 159 en la VM. Las condicionales incluyen XGETBV y excepciones por características deshabilitadas, instrucciones ilegales o privilegios insuficientes.
- Se rechazaron 2.197 formas, entre ellas 1.733 EVEX y 88 sin CPL3. Hay 327 sin muestra. La etiqueta `emitted` sólo confirma emisión para los operandos generados.
- El filtro `review=user_candidate` conserva SYSCALL y SYSENTER. Las llamadas al sistema del invitado necesitan una política de ABI de Windows. No se deben enviar sus números de servicio al núcleo anfitrión. El filtro tampoco detecta semántica incompleta de instrucciones ya admitidas.
- `fex_tables` conserva 3.688 entradas de inicializadores de 42 tablas antes de expansión. `fex_mnemonics` registra 940 nombres, con 818 coincidencias exactas, 28 alias, 66 genéricos, 18 de 32 bits, 2 reservados y 8 sin correspondencia. `fex_delta` registra 54 diferencias en cinco archivos entre las dos revisiones, limitadas a X86Tables, OpcodeDispatcher y las pruebas ASM. Se incluyen 14 nombres VEX adicionales en la revisión de Proton.
- `fex_asm` contiene 2.291 pruebas x64 y 260 de 32 bits. En dieciocho series se reprodujeron los valores de registro de 2.236 programas x64. Las catorce matrices de accesos ModRM exigen `RAX = 1` después de atravesar los casos de borde sin excepción. Otros 29 programas sin `RegData` llegaron al marcador de salida y se identifican como `completed`. Las doce discrepancias corresponden a siete casos de 3DNow!, uno de MXCSR, tres de x87 y uno de SLDT. Tres programas necesitan instrucciones Geode que el decodificador descarta en modo de 64 bits. Los once restantes incluyen llamadas o descriptores de Linux, diferencias de perfil de CPU y referencias inconsistentes. Las columnas `result` y `evidence` detallan cada caso. Entre todas las series se comprobaron los valores de 147 programas de `X87_F64` con la configuración habitual de Black.
- `fex_suites` añade 275 archivos sin duplicar esos ensambladores. Los 108 JSON de InstructionCountCI contienen 8.347 entradas, 38 marcadas para omitir. Quedan 8.131 x64 y 178 de 32 bits para evaluar con las características del anfitrión indicadas en cada archivo.

## Wine

`wine_modules` y `wine_exports` cubren 750 directorios de módulos y 735 archivos .spec. Las 135.214 declaraciones se clasifican por módulo, arquitectura, tipo, marca de stub y procedencia. El filtro `scope=x64` conserva 67.194 declaraciones, entre ellas 11.697 reenvíos. Incluye alias, datos y nombres privados. Deja aparte 41.996 de otras arquitecturas, 19.108 stubs de Wine, 3.583 heredadas, 3.224 de controladores y 109 de pruebas.

| Evidencia x64 | Declaraciones | Qué permite concluir |
| --- | ---: | --- |
| `observed` | 702 | Black resolvió ese nombre u ordinal en una prueba positiva que terminó con el resultado previsto. Falta comprobar cada variante. |
| `qualified` | 1.310 | Aparecen juntos el módulo y la función en el código Rust. Puede tratarse de una ruta incompleta o un rechazo explícito. |
| `name_only` | 4.433 | Aparece el símbolo. Falta confirmar su asociación con esa DLL. |
| `unmatched` | 60.749 | El análisis textual no encontró el nombre. Puede haber resolución por alias, ordinal, DLL invitada, generación de código u otra ruta. |

`black_calls` separa 1.268 pares de módulo y operación de las pruebas positivas y 128 de las negativas. Incluye contratos y métodos internos sin entrada directa en las tablas de Wine. Se registró cada llamada al resolverla en una compilación instrumentada. Los 603 programas PE de Black cumplieron el resultado esperado, incluidos 91 casos negativos. Una prueba positiva puede comprobar un error esperado de una API.

`wine_apisets` compara la consulta real de Black `ApiSetQueryApiSetPresenceEx` y su selección de DLL con 672 contratos. Wine proporciona destino para 555. Black declara disponibles 204, con 163 destinos iguales, 29 alternativos y 12 del CRT atendidos en el contrato mismo. Los 351 restantes con destino no se anuncian. Otros 117 carecen de destino en Wine. Una redirección diferente puede ser válida si el anfitrión implementa el mismo comportamiento.

`wine_tests` registra 904 asociaciones entre 342 módulos y 842 fuentes C únicas. Se comprobaron 235 vectores adaptados de dos fuentes de rutas y entorno. Quedan sin ejecutar 879 asociaciones con START_TEST y 23 sin esa macro detectada. `wine_idl` enumera 5.074 declaraciones de interfaz o clase y `wine_server` registra 323 solicitudes internas. Para conocer el comportamiento pendiente hay que contrastar los métodos, sus efectos y sus errores. No es necesario reproducir el protocolo privado de wineserver en Black.

## Proton

`proton_components` cubre 82 entradas raíz y 11 submódulos anidados, incluidas 45 dependencias fijadas por Git. `proton_patches` conserva las 1.090 modificaciones y 17 archivos auxiliares. Las marcas `pending` y `disabled` son propiedades de las rutas. No se infiere que todos esos cambios estén activos en una distribución de Proton.

El [mapa de comportamiento](proton-review.tsv) cubre los 1.090 parches. El campo `status` mantiene la clasificación de origen. El campo `state` evalúa qué hace Black. De los 459 parches que no pertenecían al primer grupo de revisión, 131 contienen conductas ausentes y 143 tienen cobertura parcial. Un mismo comportamiento puede aparecer en varios cambios.

| Cobertura | Parches | Criterio |
| --- | ---: | --- |
| `missing` | 459 | Falta la conducta identificada. |
| `partial` | 301 | Se implementó una parte y queda una diferencia concreta. |
| `unverified` | 0 | La lectura del código no alcanza para decidir. |
| `verified` | 47 | Una prueba identificada comprueba la conducta concreta aplicable. |
| `out_of_scope` | 283 | Se registra por qué ese mecanismo no interviene en la ruta directa. |

Las pruebas de esta publicación cubren el origen de un flujo multimedia, el orden de lectura al combinar audio y vídeo y la identidad de los mandos Sony en HID, DirectInput y XInput. Los informes de mando se inyectaron en la Mac.

El generador rechaza entradas ausentes, duplicados, identificadores de objeto distintos del árbol fijado y rutas de evidencia inválidas. Una fila verificada necesita un caso de prueba existente. Las pruebas citadas en las filas verificadas se ejecutaron en la Mac. Las demás filas proceden del análisis del código y las pruebas disponibles. Se pueden reproducir los casos verificados mediante estas órdenes desde la raíz de Black.

```sh
cargo test --locked --offline --lib -- truncated_after_a_completed_instruction_reports_next_page_but_original_rip mouse_leave_posts_once_to_the_owner_and_preserves_the_exit_point us_scan_codes_cover_the_keyboard_and_extended_modifiers dwm_frame_bounds_follow_the_live_surface
cargo test --locked --offline --lib -- alias_tests draw_text_a_indexed_compatible_bitmap keyboard_settings_are_local
cargo test --locked --offline --lib -- thread_layout_lifetime_and_focus_changes_are_separate international_maps_preserve_dead_bit_and_character_width
tools/mac-probes mf user-input map-name gdibits token-info
tools/mac-probes kbd-layout kbd-reg dead-keys keyboard-event
cargo test --locked --offline --lib -- amd64_ child_argv_alias mapped_pe_bytes cache_reuses_only_decoded killed_ partially_live shared_release fullscreen_cursor offscreen_edges us_scan_table
tools/mac-probes fixed-high dxgi-debug map-pages registry breakpoints break-unhandled user32-bounds sync-killed
BLACK_LOG=1 target/mac/release/black target/dxgi-debug.exe
tools/check-paths --reuse-mac
cargo test --locked --offline --lib -- delegate_entry_acquires vm::dll::loader vm::threads::pool::tests address_wake_and_timeout guest_map_ignores win::windows::tests::cursor window_owns_shape
tools/mac-probes cursor-warp guest-map pool-exit mf-stream mf-two raw-mouse nt-memory
cargo test --locked --offline --lib -- win::xinput::sony win::dinput::tests::sony interface_detail
c++ -std=c++20 -Wall -Wextra -Werror -O2 probes/screen-frames.cpp -o target/test-screen-frames
target/test-screen-frames
```

## Reproducción en Mac ARM64

Usar las dependencias de compilación de [Black](../../README.md), MinGW x64 con GNU as y ld, Python y las fuentes indicadas. Se necesita un checkout limpio de [FEX](https://github.com/FEX-Emu/FEX) en `490bb02f6e6b7b50f17049e5bb254bd5a6a2b779`, con los objetos de `89de358992ff7d14a789010f320d067866d9697d` disponibles, y acceso local al commit `b1ffec60acdbc2e6654eb150a3594c28a79acd57` de [Proton](https://github.com/Droid-Deck/DroidDeck-Proton). Las opciones `--fex` y `--proton` permiten señalar otras ubicaciones sin modificar repositorios compartidos.

```sh
tools/inventory --check-reviews
mkdir -p .local/inventory
curl -fL https://codeload.github.com/The412Banner/proton-wine/tar.gz/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8 -o .local/inventory/wine.tar.gz
tools/inventory --wine-archive .local/inventory/wine.tar.gz
BLACK_PROTON_ROOT=../DroidDeck-Proton BLACK_FEX_ROOT=../DroidDeck-Proton/FEX python3 -m unittest discover -s tools/tests
```

El control de referencias comprueba la revisión, las rutas y los nombres de las pruebas antes de lanzar compilaciones. El modo independiente no requiere el archivo de Wine ni una copia de FEX. La captura completa verifica el SHA-256 del archivo de Wine antes de analizarlo. El inventario publicado se generó en una copia limpia con todos los programas PE recompilados desde las fuentes. La opción `--reuse-pe` permite emplear programas de prueba propios de la misma revisión.

El informe se escribe en `target/inventory/`. El archivo `manifest.json` incluye las revisiones externas, una huella de las fuentes Rust, sondas, mapas y herramientas seleccionadas y las sumas de las tablas. Las 16 tablas coinciden byte por byte con las de la validación previa a la publicación. La suma SHA-256 del ZIP es `1fc7c5386204c02a438194fd198352fd6e837e2cb64f3c39c653bae6a0628335`. La instrumentación de llamadas sólo se compila con `black_inventory`.

### Comparar dos cortes

```sh
cp docs/inventory/black-inventory.zip target/inventory/before.zip
tools/compare-inventories target/inventory/before.zip target/inventory/black-inventory.zip
```

Sólo comparar paquetes propios. Se verifican las revisiones y las sumas de las tablas leídas. El código de salida 1 pide revisar evidencias que desaparecieron, incluso si otra DLL recibe la misma llamada. En este corte el comparador terminó con código 0. Un cambio de referencia o un paquete inválido produce el código 2.
