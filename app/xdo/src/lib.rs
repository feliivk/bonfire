//! Ocupa el sitio de `libxdo`, que la ventana trae en Linux para imitar las teclas de copiar
//! y pegar desde un menú que bonfire no tiene. La de verdad cambia de número entre una
//! distribución y otra, y donde no estaba el suyo el programa no llegaba a abrirse.

/// No hay ninguno: quien lo pide recibe [`Missing`] y sigue sin él.
pub enum XDo {}

#[derive(Debug)]
pub struct Missing;

impl XDo {
    pub fn new(_display: Option<&str>) -> Result<Self, Missing> {
        Err(Missing)
    }

    pub fn send_keysequence(&self, _keys: &str, _delay: u32) -> Result<(), Missing> {
        match *self {}
    }
}
