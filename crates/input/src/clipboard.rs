//! 剪贴板后端：X11 走 `arboard`，M1 只同步文本。

use arboard::Clipboard as Inner;

use crate::{Clipboard, InputError};

pub struct ArboardClipboard {
    inner: Inner,
}

impl ArboardClipboard {
    pub fn connect() -> Result<Self, InputError> {
        Inner::new()
            .map(|inner| Self { inner })
            .map_err(|err| InputError::Clipboard(err.to_string()))
    }
}

impl Clipboard for ArboardClipboard {
    fn get_text(&mut self) -> Result<Option<String>, InputError> {
        match self.inner.get_text() {
            Ok(text) => Ok(Some(text)),
            // 剪贴板为空不是错误。
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(err) => Err(InputError::Clipboard(err.to_string())),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<(), InputError> {
        self.inner
            .set_text(text.to_string())
            .map_err(|err| InputError::Clipboard(err.to_string()))
    }

    fn backend(&self) -> &'static str {
        "arboard-x11"
    }
}
