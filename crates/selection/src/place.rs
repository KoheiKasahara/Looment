//! Where a picture was taken, kept coarse on purpose: ten-thousandths of a
//! degree (about 11 m) are plenty to tell one stop of a trip from the next.

/// A location from the camera's GPS record, in 1/10,000 degree.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct GeoPoint {
    lat_e4: i32,
    lon_e4: i32,
}

const EARTH_RADIUS_M: f64 = 6_371_000.0;

impl GeoPoint {
    /// Rejects out-of-range values and 0°N 0°E, which cameras write when
    /// they have no fix.
    pub fn new(lat_e4: i32, lon_e4: i32) -> Option<Self> {
        ((-900_000..=900_000).contains(&lat_e4)
            && (-1_800_000..=1_800_000).contains(&lon_e4)
            && (lat_e4, lon_e4) != (0, 0))
            .then_some(Self { lat_e4, lon_e4 })
    }

    pub fn lat_e4(self) -> i32 {
        self.lat_e4
    }

    pub fn lon_e4(self) -> i32 {
        self.lon_e4
    }

    /// Distance in metres. The equirectangular approximation is within a
    /// fraction of a percent at the few-kilometre scale it is used for.
    pub fn distance_m(self, other: Self) -> f64 {
        let radians = |e4: i32| f64::from(e4) / 10_000.0 * std::f64::consts::PI / 180.0;
        let mean_lat = (radians(self.lat_e4) + radians(other.lat_e4)) / 2.0;
        let mut dlon = (radians(other.lon_e4) - radians(self.lon_e4)).abs();
        if dlon > std::f64::consts::PI {
            dlon = 2.0 * std::f64::consts::PI - dlon;
        }
        let x = dlon * mean_lat.cos();
        let y = radians(other.lat_e4) - radians(self.lat_e4);
        (x * x + y * y).sqrt() * EARTH_RADIUS_M
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_fix_and_out_of_range_values() {
        assert!(GeoPoint::new(0, 0).is_none());
        assert!(GeoPoint::new(900_001, 0).is_none());
        assert!(GeoPoint::new(0, -1_800_001).is_none());
        assert!(GeoPoint::new(356_812, 1_397_671).is_some());
    }

    #[test]
    fn measures_city_scale_distances() {
        // Tokyo Station to Shinjuku Station is about 6.2 km.
        let tokyo = GeoPoint::new(356_812, 1_397_671).unwrap();
        let shinjuku = GeoPoint::new(356_896, 1_397_006).unwrap();
        let distance = tokyo.distance_m(shinjuku);
        assert!((5_900.0..6_400.0).contains(&distance), "{distance}");
        // Across the antimeridian.
        let east = GeoPoint::new(0, 1_799_995).unwrap();
        let west = GeoPoint::new(0, -1_799_995).unwrap();
        assert!(east.distance_m(west) < 200.0);
    }
}
