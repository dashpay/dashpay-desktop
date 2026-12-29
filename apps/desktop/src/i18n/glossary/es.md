# Glosario es (España y Latinoamérica, un solo catálogo)

Manda este archivo sobre las traducciones ya presentes en `locales/es.json`: si difieren, corrige.

## Style

- **Trato:** tú (informal), como la mayoría de las apps oficiales. Nunca usted, nunca vosotros ni formas de España o de una sola región.
- **Tono:** corto, claro, cercano y sobrio, como una buena app de banco. Sin exclamaciones ni rodeos. Errores: «No se pudo…» + qué hacer («Inténtalo de nuevo.»).
- **Botones y menús:** infinitivo (Enviar, Guardar, Reintentar). Frases de instrucción: imperativo de tú (Introduce, Elige, Espera, Revisa).
- **Títulos y etiquetas:** mayúscula solo al principio y en nombres propios («Solicitud de pago», no «Solicitud de Pago»).
- **Género neutro:** no supongas el género de nadie. «¿Quieres eliminar…?» (no «¿Estás seguro?»), «Te damos la bienvenida» (no «Bienvenido»), «Se cerró tu sesión» (no «Has sido desconectado»). Con {name}: «Bloqueaste a {name}», nunca «{name} fue bloqueado»; ni «él/ella».
- **{placeholders}:** ninguna concordancia de género o número puede depender del valor. «Recibirás {amount}», «Comisión: {fee}», «Importe descontado: {amount}» (no «Se descontaron {amount}», «Llegarán {amount}»). Ante una dirección o un nombre desconocido, pon el sustantivo: «a la dirección {address}», «el nombre {username}».
- **Nombres latinos** (Dash, DashPay, CoinJoin, InstantSend, Platform, WalletConnect): sin cambios ni plural. «Dash» es masculino («tu Dash», «no hay Dash»). Platform, DashPay, InstantSend y WalletConnect van sin artículo («en Platform», «saldo de Platform»). CoinJoin: «mezcla CoinJoin», «saldo de CoinJoin».
- **Comillas:** “ ” (nombres de botones, apps, etiquetas). No «».
- **Puntuación:** “…” es un solo carácter, sin espacio antes. Abrir siempre ¿ y ¡. Sin espacio antes de : ; ? !. Tras dos puntos, minúscula. Porcentaje pegado: «100%».
- **Números:** cifras occidentales; miles con punto: «1.000 Dash», «4.000 Dash», «100.000». No toques los números que llegan en {placeholders}. Los ejemplos que el usuario debe teclear en un campo de importe conservan el punto decimal («0.5»).
- **Plurales:** `one` (1) y `other` (0, 2+). Concuerda todo: «1 moneda retenida» / «{count} monedas retenidas». Si CLDR pide `many` (millones), usa la forma de `other`.
- **Este equipo:** «este equipo» para el ordenador/computadora; «teléfono» (no «móvil» ni «celular»); «dispositivo» si sirve para ambos. Teléfono: «toca»; escritorio: «haz clic» solo si el inglés dice «click»; si no, «elige».

## Terms

### Navegación y acciones

| English | Español | Nota |
|---|---|---|
| Home / Activity | Inicio / Actividad | |
| Pay / Send / Receive | Pagar / Enviar / Recibir | Sustantivos: pago, envío, recepción. |
| Scan | Escanear | No «Explorar» ni «Scanear». |
| Transfer | Transferir; transferencia | Solo mover saldo entre bolsillos o propiedad de un nombre. No sustituye a Enviar. |
| Move / Move money | Mover / Mover dinero | Sustantivo: movimiento. |
| Swap | Intercambiar; intercambio | Pestaña estrecha: «Intercambio». |
| Spend & buy | Gastar y comprar | |
| More / Settings / Tools / Contacts | Más / Ajustes / Herramientas / Contactos | No «Configuración». |
| Share (botón) | Compartir | |
| share (parte de masternode) | participación | |
| Copy / Copied / Paste | Copiar / Copiado (-a, según lo copiado) / Pegar | «Dirección copiada». |
| Save / Cancel / Close / Back | Guardar / Cancelar / Cerrar / Atrás | «Go back» en frase: «vuelve atrás». |
| Next / Continue / Done | Siguiente / Continuar / Listo | |
| Edit / Add | Editar / Añadir | No «Modificar» ni «Agregar». |
| Delete | Eliminar | Borra algo para siempre. |
| Remove | Quitar | Lo saca de una lista o de la app. «Remove wallet»: «Quitar billetera». «Delist»: «Quitar de la venta». |
| Try again / Retry | Reintentar | En frase: «Inténtalo de nuevo». |
| View / Show / Hide | Ver / Mostrar / Ocultar | |
| Details / Review / Confirm | Detalles / Revisar / Confirmar | |
| Accept / Ignore / Unignore | Aceptar / Ignorar / Dejar de ignorar | |
| Reject / Approve | Rechazar / Aprobar | |
| Dismiss / Discard | Descartar | |
| Finish / Resume / Stop | Terminar / Reanudar / Detener | |
| Lock / Unlock | Bloquear / Desbloquear; bloqueada | Nunca «Abrir» ni «Asegurar». |
| Sign / Verify / Sign in | Firmar / Verificar / Iniciar sesión | |
| Import / Export / Restore | Importar / Exportar / Restaurar | |
| Back up | Hacer copia de seguridad | Estrecho: «Respaldar». Nunca solo «Copiar». |
| Reset | Restablecer | «Restart» es «Reiniciar». |
| Rescan | Reescanear; reescaneo | |
| Abandon (transaction) | Abandonar; abandonada | No «Cancelar» ni «Eliminar». |
| Hold / Release (coins) | Retener / Liberar | |
| Hold (tener) | tener | «tokens you hold»: «tokens que tienes». «Hold the QR»: «Sostén». |
| Disconnect / Open / Max | Desconectar / Abrir / Máx. | |

### Dinero

| English | Español | Nota |
|---|---|---|
| balance | saldo | No «balance». |
| amount | importe | No «monto» ni «cantidad» para dinero. |
| fee / fees | comisión / comisiones | Nunca «tarifa», «costo» ni «coste». |
| network fee / Platform fee | comisión de red / comisión de Platform | |
| fee rate | tasa de comisión | |
| transaction / transaction ID | transacción / ID de la transacción | Estrecho: «ID de transacción». |
| payment / payment request / payment link | pago / solicitud de pago / enlace de pago | |
| recipient | destinatario | En etiquetas cortas: «Para». |
| address / address book | dirección / libreta de direcciones | Estrecho: «Libreta». |
| note | nota | Aviso «Note:»: «Ten en cuenta:». |
| memo | memo | Solo el memo de un depósito o intercambio. «Message» de una solicitud: «Mensaje». |
| label | etiqueta | |
| change (monedas que vuelven) / change address | cambio / dirección de cambio | |
| Change (verbo) / a change | Cambiar / cambio | En botones siempre verbo. |
| coin / UTXO | moneda / UTXO | |
| coin control | control de monedas | «Lock/Unlock unspent»: «Bloquear/Desbloquear no gastadas». |
| confirmation / confirmed / pending / unconfirmed | confirmación / confirmada / pendiente / sin confirmar | Concuerda con «transacción» (f.) o «pago» (m.). |
| locked by InstantSend | asegurado (-a) con InstantSend | Chip «Locked»: «Asegurado». Nunca «Bloqueado» para un pago recibido. |
| block / block height | bloque / altura de bloque | «Blocked» (dirección no admitida): «Bloqueada». |
| spendable / available | disponible para gastar / disponible | |
| on hold | retenido (-a) | «reserved coins»: «monedas reservadas». |
| exchange rate | tipo de cambio | |
| limit / minimum / maximum | límite / mínimo / máximo | |
| expires / expired | vence / vencido (-a) | No «caduca». |
| refund | reembolso; reembolsar | |
| order (compra) | pedido | |
| order (secuencia) | orden | «en el orden correcto». |
| quote | cotización | No «presupuesto». |
| gift card / merchant / barcode / card number | tarjeta de regalo / comercio / código de barras / número de tarjeta | |

### Categorías fiscales

| English | Español | Nota |
|---|---|---|
| income / expense | Ingreso / Gasto | |
| transfer in / transfer out | Transferencia entrante / saliente | Estrecho: «Transf. entrante», «Transf. saliente». |
| internal | Interna | Sola. Nunca «transferencia interna». |

### Billetera y claves

| English | Español | Nota |
|---|---|---|
| wallet / wallet file | billetera / archivo de la billetera | No «cartera» ni «monedero». |
| recovery phrase | frase de recuperación | Las 12 o 24 palabras. Nunca «semilla» ni «frase mnemotécnica». |
| extra recovery word / BIP39 passphrase | palabra de recuperación adicional / frase de contraseña BIP39 | Según use el inglés una u otra (teléfono / escritorio). |
| passphrase | contraseña | La que desbloquea la billetera en el equipo. |
| password | contraseña | Solo ajena a la billetera, siempre calificada: «gestor de contraseñas», «contraseña de tu cuenta». |
| PIN | PIN | |
| biometrics / fingerprint / face | biometría / huella / reconocimiento facial | Touch ID, Face ID, Windows Hello sin traducir. |
| private key / public key / extended public key | clave privada / clave pública / clave pública extendida | Siempre «clave», nunca «llave». |
| viewing key | clave de visualización | |
| watch-only wallet | billetera de solo lectura | Etiqueta corta: «Solo lectura». |
| hardware wallet | billetera de hardware | |
| backup | copia de seguridad | Estrecho: «Copia». |
| encrypt / decrypt | cifrar / descifrar | No «encriptar». |
| auto-lock | bloqueo automático | |
| derivation path / message signature | ruta de derivación / firma del mensaje | |

### Shielded (se traduce, como en las apps oficiales)

| English | Español | Nota |
|---|---|---|
| Shielded (etiqueta sola, saldo) | Blindado | Masculino: se sobrentiende «saldo». |
| Shielded balance | saldo blindado | «Move to Shielded»: «Mover al saldo blindado»; «from Shielded»: «desde el saldo blindado»; «in Shielded»: «en el saldo blindado». Nunca «a Blindado». |
| Shielded address / payment | dirección blindada / pago blindado | |
| Shield / Unshield | Blindar / Desblindar | Botones con importe: «Blindar {amount}». |
| shielding / unshielding | Blindando… / Desblindando… | En frase: «el blindaje», «el desblindaje». |

### Platform

| English | Español | Nota |
|---|---|---|
| Platform / Platform balance | Platform / saldo de Platform | Nunca «Plataforma». |
| identity / identity balance | identidad / saldo de identidad | |
| credits | créditos | |
| Top Up | Recargar; recarga | |
| Withdraw / withdrawal | Retirar / retiro | |
| username | nombre de usuario | Estrecho: «Usuario». |
| contested username | nombre de usuario en disputa | |
| display name / profile / profile picture | nombre visible / perfil / foto de perfil | |
| contact request / invitation | solicitud de contacto / invitación | |
| register / token / document / contract | registrar / token / documento / contrato | |

### Sincronización y CoinJoin

| English | Español | Nota |
|---|---|---|
| network | red | |
| Mainnet / Testnet | Mainnet / Testnet | Femeninos («la red» implícita). «test network»: «red de pruebas». |
| sync / syncing / synced | sincronizar, sincronización / Sincronizando… / Sincronizado | |
| up to date | Al día | «update» es «actualizar». |
| peer / node / header | par (pares) / nodo / encabezado | |
| connection / offline | conexión / Sin conexión | |
| mix / mixing / mixed coins | mezclar / mezcla / monedas mezcladas | |
| rounds / denomination / session | rondas / denominación / sesión | |

### Masternodes

| English | Español | Nota |
|---|---|---|
| masternode / evonode | masternode / evonode | Masculinos; plural con -s. No «nodo maestro». |
| shared masternode / share | masternode compartido / participación | |
| standby (dissolution) | disolución de reserva | Sola: «reserva». |
| dissolve / dissolution | disolver / disolución | |
| collateral / collateral transaction | colateral (m.) / transacción de colateral | También en CoinJoin; no «garantía». |
| owner / operator / voting key | clave de propietario / de operador / de voto | |
| payout address / payout | dirección de pago / pago | «payout» del operador: «pago al operador». |
| operator reward / service address | recompensa del operador / dirección del servicio | |
| registration | registro | |
| banned (PoSe) | baneado (PoSe) | No «bloqueado». |
| proposal / budget / superblock | propuesta / presupuesto / superbloque | |
| vote (yes / no / abstain) | votar; voto (Sí / No / Abstención) | Botón: «Abstenerse». |
| voting deadline / funding / quorum | cierre de la votación / fondos / quórum | «Funding limit»: «límite de fondos». |

### Ajustes

| English | Español | Nota |
|---|---|---|
| appearance / light / dark | Apariencia / Claro / Oscuro | |
| language / currency / notifications | Idioma / Moneda / Notificaciones | «Local currency»: «Moneda local». |
| security / advanced / developer options / experimental | Seguridad / Avanzado / Opciones de desarrollador / Experimental | |
| discreet mode / hide balances | modo discreto / Ocultar saldos | |
| permission / location / camera | permiso / ubicación / cámara | |
| update / restart | actualizar, actualización / reiniciar | |
| release notes / diagnostics / log | notas de la versión / diagnóstico / registros | «log» siempre en plural o «registros de diagnóstico», para no confundirlo con «registro». |

## Traps

1. **Passphrase ≠ frase de recuperación.** «Enter your passphrase» → «Introduce tu contraseña», nunca «tu frase». «The BIP39 passphrase isn't the passphrase you unlock with» → «La frase de contraseña BIP39 no es la contraseña con la que desbloqueas…».
2. **Desconocido no es fallido.** Failed → «Pago no enviado». Unknown → «No sabemos si se envió. No vuelvas a pagar todavía.» Nunca «Error al enviar» si pudo haberse enviado.
3. **«May» es duda, no permiso.** «The payment may have been sent» → «Puede que el pago se haya enviado», no «El pago puede ser enviado».
4. **No prometas de más.** «usually», «about», «can take» se conservan: «suele», «aproximadamente», «puede tardar». «Pendiente» y «en camino» no son «recibido» ni «completado».
5. **«Can't be undone»** → «No se puede deshacer.» No «No se puede cancelar» ni «es permanente».
6. **«Removing a wallet»** → «Quitar la billetera», no «Eliminar tu Dash» ni nada que sugiera que se pierden fondos en la red.
7. **«Actually / eventually / once»:** «en realidad», «con el tiempo», «cuando» (no «actualmente», «eventualmente», «una vez» calcado: «Once it syncs» → «Cuando se sincronice»).
8. **«Your funds are safe»** → «Tus fondos están a salvo», solo si el inglés lo dice. «It's still yours» → «Sigue siendo tuyo».
9. **Calcos:** «aplicar para», «soportar», «remover», «checar/chequear», «presione», «por favor» en cada frase, pasiva «fue enviado por». Di «solicitar», «admitir», «quitar», «comprobar», «pulsa/toca»; omite «por favor».
10. **Billete y cambio:** «change» tras pagar es el cambio que vuelve a tu billetera; no «modificación». «Exchange» (empresa) → «exchange»; «exchange rate» → «tipo de cambio».
11. **Spend / spent:** «gastar / gastada». «Unspent» → «no gastada», no «sin usar».
12. **Fee:** «No Dash for the fee» → «No hay Dash para la comisión». Nunca «costo de la red».
