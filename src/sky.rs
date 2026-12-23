//! Colours of the home screen background, following time of day and weather.

/// Colours as 0xRRGGBB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    /// Gradient from the top of the screen to the horizon.
    pub air: [u32; 5],
    /// Hills from far to near.
    pub hills: [u32; 3],
}

const NIGHT: Sky = Sky {
    air: [0x070b1f, 0x0e1638, 0x1a2450, 0x2a3463, 0x3a4474],
    hills: [0x1f2a52, 0x151c3c, 0x0a0f24],
};
const TWILIGHT: Sky = Sky {
    air: [0x1b2a52, 0x41508a, 0x9a7ba0, 0xe39d8d, 0xf8cf9c],
    hills: [0x8c6c92, 0x4c4a7c, 0x151f42],
};
const DAY: Sky = Sky {
    air: [0x17508c, 0x25669f, 0x3a7cb0, 0x6aa3c4, 0xb9d6da],
    hills: [0x3f7a78, 0x2c5f66, 0x12333f],
};

/// Minutes before and after sunrise and sunset that count as twilight.
const TWILIGHT_MINUTES: u32 = 45;

/// All times in minutes since midnight.
pub fn sky(now: u32, sunrise: u32, sunset: u32, wet: bool) -> Sky {
    let near = |time: u32| now.abs_diff(time) <= TWILIGHT_MINUTES;
    let sky = if near(sunrise) || near(sunset) {
        TWILIGHT
    } else if now > sunrise && now < sunset {
        DAY
    } else {
        NIGHT
    };
    if wet {
        Sky {
            air: sky.air.map(greyed),
            hills: sky.hills.map(greyed),
        }
    } else {
        sky
    }
}

/// Takes away two thirds of the colour but keeps the brightness.
fn greyed(colour: u32) -> u32 {
    let [_, r, g, b] = colour.to_be_bytes().map(u32::from);
    let grey = (r * 30 + g * 59 + b * 11) / 100;
    let mix = |c: u32| ((c + 2 * grey) / 3) as u8;
    u32::from_be_bytes([0, mix(r), mix(g), mix(b)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_sun() {
        let at = |hour: u32, minute: u32| sky(hour * 60 + minute, 495, 955, false);
        assert_eq!(at(3, 0), NIGHT);
        assert_eq!(at(8, 0), TWILIGHT);
        assert_eq!(at(12, 0), DAY);
        assert_eq!(at(16, 5), TWILIGHT);
        assert_eq!(at(23, 0), NIGHT);
    }

    #[test]
    fn rain_makes_it_grey() {
        assert_eq!(greyed(0x808080), 0x808080);
        assert_eq!(greyed(0xff0000), 0x873232);
        assert_ne!(sky(720, 495, 955, true), DAY);
    }
}
