# Black

- La prioridad es el rendimiento. Medir las rutas relevantes en ARM64, conservar una referencia reproducible y contrastar el resultado del programa además del tiempo. Separar tiempo de arranque, duración de cuadro y FPS.
- Para saber dónde se va el tiempo, usar `tools/prof record` o añadir `BLACK_PERF=1` y luego `tools/prof report`. Leer primero `summary.md` y comparar con `tools/prof diff`. Formato y límites en `docs/prof.md`.
- El traductor debe ser propio y general. Resolver instrucciones y API compartidas entre juegos. Evitar excepciones por nombre de título o dirección de ejecutable.
- Mantener el trabajo independiente de DroidDeck. Si se crea una aplicación de Android, llamarla DroidDeck Black y usar un identificador, almacenamiento y procesos independientes.
- Mantener ejecutables comerciales, bibliotecas de los juegos, trazas privadas y credenciales fuera de Git. Usar copias locales en `.local/`.

## Trabajo en paralelo

- Coordinar con la otra sesión antes de usar la Legion. Un único responsable maneja el dispositivo. El resto del equipo valida en la Mac. `tools/legion-cycle` crea de forma atómica `/tmp/droiddeck-<serial>.lock` y comprueba el archivo `owner` antes de liberarlo. Respetar el mismo protocolo para otras pruebas físicas. Nunca retirar un bloqueo ajeno.
- Distribuir tareas por subsistema y archivo. Antes de volver a lanzar un juego, reproducir el fallo en Mac cuando haya datos suficientes. Para Direct3D 12 usar `tools/check-pipeline12 LOG` y verificar los píxeles con una prueba x64. Los registros privados viven en `.local/cycles/`.
- Distinguir una llamada aceptada, una imagen correcta, una entrada verificada y una partida estable. Registrar los tiempos de compilación, lanzamiento, ejecución y cuadros por separado. Al cambiar una ruta frecuente, conservar una medición de referencia y comprobar el resultado.
