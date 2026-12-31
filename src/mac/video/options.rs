use crate::mac::Region;
use objc2_foundation::{NSUserDefaults, ns_string};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resolution {
    Hd,
    FullHd,
    Native,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Options {
    pub resolution: Resolution,
    pub fps: i32,
    pub system_audio: bool,
    pub microphone: bool,
    pub cursor: bool,
}

impl Options {
    pub fn load() -> Self {
        let d = NSUserDefaults::standardUserDefaults();
        Self {
            resolution: match d.integerForKey(ns_string!("videoResolution")) {
                720 => Resolution::Hd,
                -1 => Resolution::Native,
                _ => Resolution::FullHd,
            },
            fps: match d.integerForKey(ns_string!("videoFPS")) {
                24 => 24,
                60 => 60,
                _ => 30,
            },
            system_audio: !d.boolForKey(ns_string!("videoMuteSystem")),
            microphone: d.boolForKey(ns_string!("videoMicrophone")),
            cursor: !d.boolForKey(ns_string!("videoHideCursor")),
        }
    }

    pub fn save(self) {
        let d = NSUserDefaults::standardUserDefaults();
        let size = match self.resolution {
            Resolution::Hd => 720,
            Resolution::FullHd => 1080,
            Resolution::Native => -1,
        };
        d.setInteger_forKey(size, ns_string!("videoResolution"));
        d.setInteger_forKey(self.fps as isize, ns_string!("videoFPS"));
        d.setBool_forKey(!self.system_audio, ns_string!("videoMuteSystem"));
        d.setBool_forKey(self.microphone, ns_string!("videoMicrophone"));
        d.setBool_forKey(!self.cursor, ns_string!("videoHideCursor"));
    }

    pub fn dimensions(self, area: Region) -> (usize, usize) {
        let size = area.rect.size;
        self.resolution
            .fit(size.width * area.scale, size.height * area.scale)
    }
}

impl Resolution {
    // Limit both axes, including for portrait crops. Never enlarge a small
    // selection. H.264 with 4:2:0 chroma needs even output dimensions.
    fn fit(self, width: f64, height: f64) -> (usize, usize) {
        let short = match self {
            Self::Hd => 720.,
            Self::FullHd => 1080.,
            Self::Native => f64::INFINITY,
        };
        let scale = (short / width.min(height))
            .min(short * 16. / 9. / width.max(height))
            .min(1.);
        let even = |px: f64| ((px * scale / 2.).floor() as usize).max(1) * 2;
        (even(width), even(height))
    }
}

#[cfg(test)]
mod tests {
    use super::Resolution::*;

    #[test]
    fn fit_landscape_portrait_square_and_small_odd_crops() {
        assert_eq!(FullHd.fit(3840., 2160.), (1920, 1080));
        assert_eq!(Hd.fit(2160., 3840.), (720, 1280));
        assert_eq!(FullHd.fit(2400., 2400.), (1080, 1080));
        assert_eq!(Hd.fit(605., 303.), (604, 302));
        assert_eq!(Native.fit(2881., 1801.), (2880, 1800));
    }
}
