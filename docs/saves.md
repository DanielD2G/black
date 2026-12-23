# Partidas guardadas

Con `BLACK_SAVE_DIR` lo que un juego escribe queda en disco y sigue ahí al volver a abrirlo. Sin esa variable todo vive en memoria, como antes. Es una carpeta propia de Black, una por juego. Si no se puede usar, el juego no arranca: es preferible a jugar sin guardar.

| Variable | Efecto |
| --- | --- |
| `BLACK_USER_FILES` | Carpeta `drive_c/users/steamuser` del prefijo, donde DroidDeck guarda las partidas. Si no existe, Black la crea. |
| `BLACK_SAVE_DIR` | Carpeta de Black para este juego, con ruta absoluta. |
| `BLACK_SAVE_SHARED=0` | Trabajar con una copia propia en vez de las partidas del prefijo. |

## Compartidas o con copia propia

- **Copia propia.** Con `BLACK_SAVE_SHARED=0`, o sin `BLACK_USER_FILES`. La primera vez se copia la carpeta del usuario, `Public` y `ProgramData` del prefijo a `files/`. Desde ahí Black no vuelve a mirar el prefijo ni lo modifica nunca. Lo que se avance después en DroidDeck no aparece en Black, ni al revés.
- **Compartidas (por defecto).** El juego usa los mismos archivos que DroidDeck, con sus nombres, fechas y mayúsculas. Lo guardado en uno sigue en el otro, y la nube de Steam lo sube. `BLACK_SAVE_DIR` sigue haciendo falta para el diario y los respaldos. Si el juego se abre en Black antes que en DroidDeck, Black crea la carpeta del usuario y Proton conserva lo que encuentra al preparar el prefijo. Lo guardado antes con copia propia queda en `files/`, pero no se mezcla.

Black y DroidDeck no deben tener abierto el mismo juego a la vez con partidas compartidas.

## Qué se guarda

Las carpetas del usuario, `C:\Users\Public`, `C:\ProgramData` y lo que el juego escriba junto a su ejecutable. Quedan en memoria `AppData\Local\Temp`, los archivos `.log`, `C:\Windows` y `Program Files`. Con copia propia, cambiar o borrar un archivo instalado solo afecta a `files/game`. Con partidas compartidas cambia el archivo instalado, como en DroidDeck, con respaldo previo.

No entran en esta versión:

- **El registro de Windows.** Sigue en memoria. Los juegos que guardan ahí ajustes o progreso, como los que usan `PlayerPrefs` de Unity, los pierden al cerrar.
- **La API de archivos de Steam Cloud** (`ISteamRemoteStorage::FileWrite`). Black no la tiene.
- **Escribir a través de un archivo mapeado.** Solo se admite el mapeo de lectura.

## Cómo llega a disco

El juego trabaja con la copia en memoria. Al cerrar, mover, reemplazar o borrar un archivo, su estado final pasa al hilo `black-saves`, que comparte los bytes sin copiarlos.

1. Los cambios que llegan juntos forman un grupo. Termina tras 50 ms sin cambios o a los 250 ms.
2. Los archivos nuevos se escriben enteros en `staged/`.
3. Lo que se va a reemplazar se copia a `backups/`.
4. `journal` anota los pasos que faltan, con una suma de comprobación.
5. Cada archivo cambia mediante un `rename` y al final se borra el diario.

Si el proceso muere antes del paso 4 queda la partida anterior. Si muere después, el próximo arranque termina el grupo. Borrar una partida y renombrar su reemplazo caen en el mismo grupo cuando van seguidos. Lo guardado en los últimos 250 ms aproximadamente puede perderse con un cierre forzado, y entonces queda la versión anterior. Con SIGTERM o un fallo del proceso, Black espera hasta dos segundos a que termine lo pendiente.

Un archivo que el juego mantiene abierto se guarda cuando lleva 5 s sin cambios, 1 s si llamó a `FlushFileBuffers`, o al minuto. Como puede estar a medias, antes se respalda siempre la versión anterior.

Con el disco lleno se conserva la partida anterior y se reintenta cada dos segundos. Con menos de 32 MB libres, crear o truncar una partida devuelve `ERROR_DISK_FULL` para que el juego lo sepa.

Las rutas se recorren sin seguir enlaces simbólicos. Un `..` no sale de las carpetas de la tabla.

## Respaldos

`backups/<lugar>/<ruta del archivo>/` guarda una copia antes del primer cambio de cada sesión, y también si otro programa cambió el archivo mientras tanto. El nombre es un número de orden y la fecha.

- `.first`: la primera versión que Black encontró. No se borra nunca.
- `.copy`: las cinco últimas, o una si pesa más de 16 MB.
- `.unsaved`: algo que Black no pudo poner en su lugar, por ejemplo porque otro programa guardó antes.

Para recuperar una partida, cerrar el juego y copiar la versión elegida sobre el archivo original.

## Pruebas

```sh
tools/mac-build --test
tools/check-saves
BLACK_TEST_SAVES=shared tools/steam-test ...
```

Las unitarias cortan un grupo en cada uno de sus pasos y comprueban que quede entero el anterior o el nuevo. `tools/check-saves` ejecuta un programa x64 que guarda sin parar, lo mata en momentos al azar y comprueba las partidas al abrirlo de nuevo, en ambos modos. En la tablet, `BLACK_TEST_SAVES=1` usa una copia propia en `/root/.cache/black-saves/<appid>`, y `BLACK_TEST_SAVES=shared` prueba el modo compartido sobre una copia de la carpeta del usuario, junto a la anterior. Ninguna escribe en el prefijo real.

## Cambios que necesita Steamroid

En `droiddeck-black`, dentro de `black_environment`:

1. Definir `BLACK_SAVE_DIR` como `real(STATE + "/saves/" + app, root, binds)`, siempre. `app` es el identificador de Steam.
2. Definir `BLACK_USER_FILES` siempre que haya `STEAM_COMPAT_DATA_PATH`. Hoy solo se define si la carpeta existe, y entonces un juego nuevo guardaría en la copia propia y su progreso no pasaría a DroidDeck. Con esto las partidas quedan compartidas.
3. Para que la nube de Steam suba lo guardado en Black, el nombre con el que se registra la herramienta debe contener «proton». Según `tools/bionic-runtime/build.sh`, sin eso Steam omite las carpetas de Windows de `compatdata`. `steamroid-black` no lo contiene. Falta comprobarlo en la tablet.

El aviso de que el progreso se pierde se puede quitar cuando Steamroid use un Black con este cambio y defina `BLACK_SAVE_DIR`. Conviene avisar aparte de lo que sigue sin guardarse.
