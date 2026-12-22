use gpui::*;
use std::borrow::Cow;

macro_rules! icons {
    ($($name:ident: $file:literal),* $(,)?) => {
        $(pub const $name: &str = $file;)*

        fn bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $($name => Some(include_bytes!(concat!("../../assets/", $file))),)*
                _ => None,
            }
        }
    };
}

icons! {
    MARK: "mark.svg",
    MARK_LIGHT: "mark-light.svg",
    BARS: "icons/bars.svg",
    CHECK: "icons/check.svg",
    CHEVRON: "icons/chevron.svg",
    CLOSE: "icons/close.svg",
    COPY: "icons/copy.svg",
    DEPOSIT: "icons/deposit.svg",
    MOON: "icons/moon.svg",
    PLUS: "icons/plus.svg",
    POWER: "icons/power.svg",
    RING: "icons/ring.svg",
    RULER: "icons/ruler.svg",
    STAR: "icons/star.svg",
    STAR_FILLED: "icons/star-filled.svg",
    SUN: "icons/sun.svg",
    SWAP: "icons/swap.svg",
    WALLET: "icons/wallet.svg",
    WITHDRAW: "icons/withdraw.svg",
}

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon(path: &'static str, size: f32, color: Rgba) -> Svg {
    svg().path(path).size(px(size)).flex_none().text_color(color)
}
