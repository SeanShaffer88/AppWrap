<div align="center">

<img src="../appwrap-icon.png" alt="AppWrap" width="112">

# AppWrap

[English](../../README.md) · **Español** · [Français](README.fr.md) · [Deutsch](README.de.md) · [Italiano](README.it.md) · [Português (Brasil)](README.pt-BR.md) · [Polski](README.pl.md) · [日本語](README.ja.md) · [简体中文](README.zh-Hans.md)

</div>

![AppWrap Studio 1.16.4](../screenshots/appwrap-1.16.4-studio.png)

**Crea tus propios instaladores de Windows.**

AppWrap reúne la creación de Windows Setup (.exe) y paquetes PortableApps en un espacio de trabajo orientado al uso sin conexión. La CLI automatiza la compilación de Windows Setup. Windows 11 x64 es el objetivo verificado.

> Guía rápida traducida automáticamente, pendiente de revisión. Los enlaces de documentación no implican una interfaz Studio localizada. El manual detallado en inglés permanece como referencia.

## Descargar

Esta guía describe la versión estable 1.17.0. El instalador MSI instala Studio para tu usuario; el PAF instala el paquete PortableApps, desde el que se ejecuta `AppWrapPortable.exe`. El EXE de ejemplo es un instalador generado inerte, no el instalador de Studio.

[Última estable](https://github.com/SeanShaffer88/AppWrap/releases/latest)

- [MSI Windows Studio](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Setup.msi)
- [PortableApps Studio](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Portable.paf.exe)
- [EXE de ejemplo inerte](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Sample-Setup.exe)
- [Notas y SHA-256](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0)

**Seguridad:** descarga desde la publicación oficial y verifica los SHA-256 de las notas de esa versión. La coincidencia del hash comprueba integridad, no identidad independiente del editor; no son afirmaciones de firma Authenticode. Para el EXE de ejemplo, comprueba su clave pública Ed25519 con las notas de publicación confiables, fuera del instalador; no confíes en una clave copiada del archivo. No se aplica la clave de ejemplo al MSI/PAF. Si no puedes verificar el archivo o su origen, detente y no omitas alertas automáticamente.

Studio requiere Microsoft Edge WebView2 Runtime; para un PC sin conexión, consigue previamente el instalador x64 independiente Evergreen. La CLI y el servidor MCP stdio no lo necesitan.

## Primer paquete

1. Suelta o selecciona la carpeta de la aplicación y revisa los datos detectados localmente, sin ejecutar la aplicación.
2. Elige Windows Installer, PortableApps o ambos y el destino.
3. Abre Advanced Options para revisar el manifiesto, firma y opciones; Windows Setup requiere una clave de firma local explícita. PortableApps necesita una carpeta fuente con formato válido y herramientas fijadas y autorizadas.
4. Compila localmente y prueba el resultado antes de distribuirlo. Ctrl+S guarda; F7 abre el flujo de compilación. La vista de navegador no puede compilar.

## Actualizaciones de los instaladores generados

Estas reglas se aplican a los EXE generados por el runtime actual, no al MSI/PAF de Studio. Las actualizaciones automáticas sin preguntas solo se admiten con paquetes estrictamente más nuevos, compatibles, firmados y de propiedad verificada para el usuario actual. Las primeras instalaciones muestran el asistente. Las rutas ambiguas, cambios de firmante, alcance de máquina e integraciones complejas requieren revisión; se rechazan downgrades. Se conservan las opciones de acceso directo/inicio verificadas.

`upgrade_close_window_class` es una opción explícita para una app firmada con contrato de cierre ordenado; la app debe guardar y salir o vetar WM_CLOSE. `upgrade_hidden_restart_flag` permite restaurar su ventana principal oculta únicamente si el contrato firmado se verifica. Setup no fuerza el cierre, no restaura memoria sin guardar ni copia líneas de comando. Solo reinicia una app verificada que estaba en ejecución; una app cerrada permanece cerrada. Si se rechaza el cierre, no se cambia el payload. El escenario de fallo previo a escritura permite intentar reabrir la app anterior verificada.

Los ayudantes propios de AppWrap ocultan su consola, no las ventanas deliberadas por terceros ni UAC. Los paquetes existentes mantienen el runtime incorporado hasta regenerarlos. Consulta los límites de la verificación nativa antes de distribuir.

## Herramientas y seguridad

La CLI y MCP comparten la lógica de Studio. El servidor `AppWrap.exe --mcp` usa stdio sin servicio de red. Las operaciones con elevación, PowerShell, servicios, firewall y plugins requieren aprobación explícita. Se verifican hashes y firmas del contenido, se registran cambios y se rechazan estados inseguros o inciertos. Plugins optativos fijados por SHA-256. La telemetría local está desactivada por defecto.

[Manual completo (inglés)](../../README.md) · [Manifiesto](../MANIFEST.md) · [CLI](../CLI.md) · [MCP](../MCP.md) · [Seguridad](../SECURITY.md) · [Verificación](../VERIFICATION.md) · [Licencia MIT](../../LICENSE)

<!-- Source: AppWrap main 9d4df545e82bc948b334c6a2e93a2936c9efa709 and README pilot; machine translated, review pending. -->
