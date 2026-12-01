//! The tree cover pyramid's ramp and the date the cover fades by: ports of web/src/tiles/tree-cover.ts's
//! `coverRamp` with TREE_COVER_COLOR (web/src/overlays/colors.ts) and treeCoverOpacity
//! (web/src/overlays/shelter.ts). The pyramid draws through [`crate::draw_wash`].

use crate::calendar::LocalClock;
use crate::phenology::rain_tau;
use crate::wash::{Channel, Ramp, Theme};

/// The finest level of the tree cover pyramid; from the next the web strokes the cover as lines,
/// and until those are drawn the pyramid is magnified to stand in.
pub const TREE_COVER_MAX_NATIVE_ZOOM: u32 = 13;

/// The coarsest level the tree cover pyramid is baked at.
pub const TREE_COVER_MIN_ZOOM: u32 = 9;

/// The tree cover layer's color, a grayer sage than the canopy's teal, as RGB.
pub fn tree_cover_color(theme: Theme) -> [u8; 3] {
    let [_, red, green, blue] = match theme {
        Theme::Light => 0x56705c_u32,
        Theme::Dark => 0xa9c7b0,
    }
    .to_be_bytes();
    [red, green, blue]
}

/// The tree cover pyramid's ramp: the layer's one color, its alpha the tile's and nothing else.
pub fn tree_cover_ramp(theme: Theme) -> Ramp {
    Ramp {
        stops: vec![tree_cover_color(theme)],
        value: Channel::Alpha,
        value_full: 1.0,
        alpha: Channel::Alpha,
        alpha_full: 1.0,
        alpha_curve: 1.0,
        max_alpha: 1.0,
        relief: None,
        relief_scale: 1.0,
    }
}

/// The tree cover layer's opacity on the local day of `clock`: the share of rain a crown keeps
/// off, which the router shelters by, following the leaf curve unless the city is `evergreen`.
pub fn tree_cover_opacity(clock: &LocalClock, evergreen: bool) -> f64 {
    rain_tau(clock, evergreen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phenology::RAIN_IN_LEAF;

    fn on(month: u32, day: u32) -> LocalClock {
        LocalClock {
            year: 2026,
            month,
            day,
            seconds_of_day: 12 * 3600,
            epoch_ms: 0,
        }
    }

    #[test]
    fn new_york_fades_to_fifteen_percent_bare_and_is_the_routers_weight_between() {
        let (january, april, july) = (on(1, 15), on(4, 24), on(7, 15));
        assert!((tree_cover_opacity(&july, false) - RAIN_IN_LEAF).abs() < 1e-12);
        assert!((tree_cover_opacity(&january, false) - 0.15).abs() < 1e-12);
        let spring = tree_cover_opacity(&april, false);
        assert!(spring > tree_cover_opacity(&january, false));
        assert!(spring < tree_cover_opacity(&july, false));
        assert_eq!(spring, rain_tau(&april, false));
    }

    #[test]
    fn an_evergreen_citys_tree_cover_draws_at_the_in_leaf_strength_all_year() {
        assert_eq!(tree_cover_opacity(&on(1, 15), true), RAIN_IN_LEAF);
        assert_eq!(tree_cover_opacity(&on(7, 15), true), RAIN_IN_LEAF);
    }

    #[test]
    fn the_pyramid_is_drawn_in_the_layers_one_color() {
        let ramp = tree_cover_ramp(Theme::Light);
        assert_eq!(ramp.stops, [[0x56, 0x70, 0x5c]]);
        assert_eq!((ramp.value, ramp.alpha), (Channel::Alpha, Channel::Alpha));
        assert_eq!(
            (ramp.alpha_full, ramp.alpha_curve, ramp.max_alpha),
            (1.0, 1.0, 1.0)
        );
    }
}
