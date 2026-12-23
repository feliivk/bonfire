//! Takes the place of `libxdo`, which the window brings on Linux to imitate the copy and paste keys
//! from a menu bonfire does not have. The real one changes number from one distribution to another,
//! and where its own was missing the program could not even open.

/// There is none: whoever asks for it gets [`Missing`] and carries on without it.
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
