# bonfire

Servidores de juegos para jugar con amigos, sin abrir puertos en el router. Por
ahora, de Minecraft Java.

Creas el servidor, lo enciendes y le mandas un código a cada amigo. Ellos lo
pegan en su bonfire y entran. No hace falta tocar el router, crear cuentas ni
saber de redes.

![La portada, con los servidores como campamentos](docs/capturas/portada.png)

> Los servidores, los jugadores y los mods de las capturas son inventados.

## Abrirlo

Es un solo archivo para Windows 11 de 64 bits: `bonfire.exe`, con doble clic. En
Windows 10 debería ir igual, pero todavía no se ha probado. No está firmado, así
que Windows puede avisar la primera vez: **Más información** y **Ejecutar de
todas formas**.

La ventana usa WebView2, que ya viene con Windows 11. Si falta, bonfire lo dice al
abrirse: se descarga de
[la página de Microsoft](https://developer.microsoft.com/es-es/microsoft-edge/webview2/consumer/).

Cuando haya una versión nueva, aparece un botón abajo a la izquierda para ponerla
sin volver a instalar nada.

## Qué hace

- **Crear:** Original, Paper, Fabric, NeoForge y Forge, con el Java que
  necesite cada versión. También a partir de un modpack.
- **Empezar con el mundo que quieras:** uno nuevo, el que ya jugabas en este PC o
  un mapa descargado. Se trabaja sobre una copia.
- **Traer lo que ya tienes:** un servidor hecho a mano, una instancia de Prism o
  de otro launcher, un modpack descargado o un mundo tuyo.
- **Como instancias:** nombre, icono, grupo, copiar, exportar y accesos directos
  que lo encienden. Cada uno acampa en su paisaje, con su color de fuego: bosque,
  nieve, desierto, costa, cerezos o cueva.
- **Mods y plugins:** de Modrinth y Hangar, buscando desde la ventana. De
  CurseForge, bajando el archivo con el navegador: bonfire lo reconoce al llegar.
  Si uno no deja encender el servidor, señala el más probable y enciende sin él.
- **Modpacks:** cambiar de versión sin perder el mundo, y volver atrás durante 7
  días.
- **Jugar:** un botón abre Minecraft. Con Prism Launcher entras directo; con
  cualquier otro, el servidor sale solo en Multijugador, sin copiar la dirección.
  A tus amigos les pasa igual.
- **Los mods de quien juega:** un botón prepara un archivo con los mismos mods y el
  servidor ya puesto, y lo abre en Prism o en la app de Modrinth. También sirve
  para MultiMC y ATLauncher.
- **Amigos:** una invitación por persona, quién puede encender el servidor, quién
  es operador y la lista blanca con un clic. El chat de voz y el mapa también les
  llegan.
- **Jugadores:** quién ha entrado, cuándo y cuánto lleva. Echar o vetar con un clic,
  y devolverle a alguien lo que perdió desde una copia, sin tocar lo de los demás.
- **Cuidar el mundo:** copias automáticas, horario y volver a encender si se cae. Al
  cerrar, la ventana se puede esconder junto al reloj con todo en marcha.
- **Ajustes explicados**, y un apartado avanzado con la orden de arranque y
  `server.properties` con interruptores.
- **Ajustes de la app**, en el engranaje: qué hace al cerrarla o minimizarla,
  abrirse con el PC, el tamaño de todo y cuánto ocupa.

![Un servidor encendido, con los amigos junto al fuego](docs/capturas/servidor.png)

![La lista de mods, con su icono, su versión y de dónde salió cada uno](docs/capturas/mods.png)

## Lo que conviene saber

- Tu PC tiene que estar encendido para que jueguen los demás. Con un servidor en
  marcha, bonfire no deja que se duerma solo.
- En conexión directa, tus amigos pueden ver tu dirección IP, como en cualquier
  partida entre dos PC. Aunque le quites el acceso a alguien, con su código puede
  seguir viendo si estás conectado.
- Si dos redes no se dejan conectar directamente, el tráfico pasa cifrado por un
  servidor intermedio gratuito y se nota más retraso.
- No envía datos de uso a nadie.

## Compilarlo

Hacen falta [Rust](https://rustup.rs) y las herramientas de C++ de Visual Studio.

```powershell
cargo run --release -p bonfire
```

La primera vez tarda unos minutos.

## Licencias

Las letras, los iconos y las librerías son de otras personas. Sus licencias están en
[app/assets/licencias.txt](app/assets/licencias.txt) y
[app/assets/licencias-librerias.txt](app/assets/licencias-librerias.txt), y también
en la ventana, al pulsar el nombre de bonfire. Este proyecto no tiene relación con
Mojang, Microsoft, CurseForge ni Modrinth.
