# ABI de regiones ARM64

| Estado x64 | Registro físico |
|---|---|
| RAX, RCX, RDX, R8…R11 | x8…x14 |
| RBX, RSP, RBP, RSI, RDI | x19, x20, x21, x22, x29 |
| R12…R15 | x23…x26 |
| XMM0…5, XMM6…13, XMM14…15 | v16…21, v8…15, v30…31 |
| SF, ZF, !CF, OF | NZCV, igual a Cpu.nzcv |
| PF, AF | x15 = Cpu.parity, paridad par del byte bajo y bit 4 de x15 xor (x15 >> 32) |
| Cpu del hilo, BASE invitada | x28, x27 |
| Temporales | x0…x7, x16, x17, v0…7 y v22…29 |

x18 queda reservado. x30 cuenta importaciones en vuelo libre y lleva el saldo
con plazo explícito. RSP es una VA. Los enlaces conservan NZCV y entregan
destinos indirectos en x0. La caché guarda registros lógicos que el publicador
reasigna una sola vez antes de añadir los literales.

El puente toma RCX, RDX, R8 y R9 de x9…12. Devuelve RAX en x8. Si un
manejador puede rechazar la llamada, conserva el estado para reanudarla.
AAPCS64 preserva sólo d8…15. Los XMM pueden quedar en Cpu hasta la siguiente
región vectorial. Las mitades altas YMM permanecen en Cpu entre regiones.
El marco anfitrión de 656 bytes guarda el estado y la salida en SP+0 y +8,
la pila de 256 retornos y su cursor en +192 y +200, el ayudante x87 en +208
416 bytes de trabajo en +224 y el traspaso a importaciones nativas en +640. El puente restaura FPCR y FPSR al salir.

En entradas enlazadas o mixtas, los XMM permanecen en Cpu hasta la primera
región SIMD. El volcado omite el banco si Cpu ya tiene la copia vigente.

Cada publicación registra su rango de PC, la salida y sitios ordenados por
índice de palabra ARM de 4 bytes desde la entrada. Cada sitio da la IP x64
y el prefijo completado. Una carga anticipada señala el inicio del par.
La señal guarda el fallo y entrega la IP en x0 al volcado. Si SP+216 está
activo en un acceso de un fragmento vectorial, Cpu ya contiene el estado
incluidos los elementos retirados por gather. En otro caso se vuelcan los
registros físicos. La VM reintenta en nivel 1 y retira el registro al invalidar.

## Hilos invitados en paralelo

Con un segundo hilo invitado cada vuelo alterna entre el nivel 1 y el código
optimizado en vez de volver al planificador en cada importación o salto frío.
Una importación nativa alcanzada desde código optimizado pasa por el traspaso
de SP+640. Si el manejador la rechaza o hay una espera interrumpida pendiente,
la completa el nivel 1. El saldo de x30 acota el vuelo y sirve de muestreo. Un
bloque muestreado que cruza a nivel 1 queda pedido para compilar al instalar.
`BLACK_N2_PARALLEL=0` restaura el recorrido anterior.

La tabla de destinos indirectos tiene 8192 cubos de dos vías. Un salto por
registro consulta la tabla sin caché por sitio. Una llamada indirecta conserva
una vía por sitio antes de la tabla.

Con `BLACK_TSO=1` los accesos escalares de alineación desconocida usan LDAPR,
LDAPUR, STLR y STLUR en lugar de una barrera. Un acceso que cruza 16 bytes
falla. El manejador anota la IP x64 y la región se reconstruye con barrera
sólo en ese sitio. A partir de 4096 sitios se deja de presumir.
`BLACK_TSO_ALIGNED=0` conserva la barrera en todos.

PF y AF sólo se calculan si algún camino los lee. Al final de cada región se
decodifican hasta 24 instrucciones tras cada salida, por ambas ramas. Código
desconocido o una búsqueda agotada cuentan como lectura. CALL, RET y un salto
indirecto descartan PF y AF y conservan los otros cuatro. Un fallo puede
entregar PF y AF antiguos si el camino reanudado los sobrescribe.
`BLACK_N2_FLAGS=0` los calcula siempre. Este interruptor y el anterior forman
parte de la clave de la caché. `tools/legion-cycle` acepta los tres para una
comparación A/B.
