//! The air: the standard atmosphere, and what a weather station makes of it.

use libm::{exp, log, log10, pow, sqrt};

const SEA_LEVEL_K: f64 = 288.15;
const SEA_LEVEL_HPA: f64 = 1013.25;
/// The temperature falls by this much for each metre, up to the upper layer.
const LAPSE: f64 = 0.0065;
const UPPER_M: f64 = 11_000.0;
const UPPER_K: f64 = 216.65;
const GAS: f64 = 287.053;
pub const GRAVITY: f64 = 9.80665;
/// g / (R × lapse).
const EXPONENT: f64 = GRAVITY / (LAPSE * GAS);
pub const ZERO_CELSIUS_K: f64 = 273.15;

/// The acoustic impedance of the air of the noise tables, and that of the sea level in the standard one, in N·s/m³.
const TABLE_IMPEDANCE: f64 = 409.81;
const SEA_LEVEL_IMPEDANCE: f64 = 416.86;

/// The air at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    pub kelvin: f64,
    /// Its pressure over that of the sea level.
    pub delta: f64,
}

impl Air {
    /// The standard air at an altitude.
    pub fn standard(altitude: f64) -> Self {
        if altitude <= UPPER_M {
            let kelvin = SEA_LEVEL_K - LAPSE * altitude;
            return Self {
                kelvin,
                delta: pow(kelvin / SEA_LEVEL_K, EXPONENT),
            };
        }
        let base = pow(UPPER_K / SEA_LEVEL_K, EXPONENT);
        Self {
            kelvin: UPPER_K,
            delta: base * exp(-GRAVITY * (altitude - UPPER_M) / (GAS * UPPER_K)),
        }
    }

    pub fn theta(self) -> f64 {
        self.kelvin / SEA_LEVEL_K
    }

    /// Its density over that of the sea level.
    pub fn sigma(self) -> f64 {
        self.delta / self.theta()
    }

    pub fn celsius(self) -> f64 {
        self.kelvin - ZERO_CELSIUS_K
    }

    /// What the levels of the tables gain in this air (D29 eq. 4-6, 4-7), in dB.
    pub fn impedance_gain(self) -> f64 {
        10.0 * log10(SEA_LEVEL_IMPEDANCE * self.delta / sqrt(self.theta()) / TABLE_IMPEDANCE)
    }
}

/// The altitude of the standard atmosphere that has a pressure, in hPa.
fn pressure_altitude(pressure: f64) -> f64 {
    let (delta, base) = (
        pressure / SEA_LEVEL_HPA,
        pow(UPPER_K / SEA_LEVEL_K, EXPONENT),
    );
    if delta >= base {
        SEA_LEVEL_K / LAPSE * (1.0 - pow(delta, 1.0 / EXPONENT))
    } else {
        UPPER_M - GAS * UPPER_K / GRAVITY * log(delta / base)
    }
}

/// The pressure at an elevation that the QNH, brought to the sea level, stands for.
pub fn pressure_of_qnh(qnh: f64, elevation: f64) -> f64 {
    qnh * pow(1.0 - LAPSE * elevation / SEA_LEVEL_K, EXPONENT)
}

/// The pressure of saturated water vapour, in hPa (Magnus).
pub fn saturation(celsius: f64) -> f64 {
    6.112 * exp(17.62 * celsius / (243.12 + celsius))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    /// In m/s.
    pub speed: f64,
    /// Where it comes from, in degrees; none for a calm or a wind that varies.
    pub from: Option<f64>,
}

impl Wind {
    /// The speed of the air past an aircraft that goes over the ground at `speed` along `track`. A wind or a track
    /// without direction counts as a headwind.
    pub fn airspeed(self, speed: f64, track: Option<f64>) -> f64 {
        match (self.from, track) {
            _ if self.speed == 0.0 => speed,
            (Some(from), Some(track)) => {
                let (track, from) = (track.to_radians(), from.to_radians());
                let east = speed * libm::sin(track) + self.speed * libm::sin(from);
                let north = speed * libm::cos(track) + self.speed * libm::cos(from);
                libm::hypot(east, north)
            }
            _ => speed + self.speed,
        }
    }

    /// The headwind along a direction.
    pub fn against(self, direction: Option<f64>) -> f64 {
        match (self.from, direction) {
            (Some(from), Some(direction)) => {
                self.speed * libm::cos(from.to_radians() - direction.to_radians())
            }
            _ => self.speed,
        }
    }
}

/// The weather of an hour at a station.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    pub celsius: f64,
    /// The relative humidity, in percent.
    pub humidity: f64,
    /// In hPa.
    pub pressure: f64,
    pub wind: Wind,
    /// That of the station, over the sea.
    pub elevation: f64,
}

impl Weather {
    /// The air around an aircraft: the pressure it measures, the temperature of the station less the standard lapse.
    pub fn at_pressure_altitude(&self, altitude: f64) -> Air {
        let rise = altitude.min(UPPER_M) - pressure_altitude(self.pressure);
        Air {
            kelvin: self.celsius + ZERO_CELSIUS_K - LAPSE * rise,
            delta: Air::standard(altitude).delta,
        }
    }

    /// The air at an elevation over the sea.
    pub fn at_elevation(&self, elevation: f64) -> Air {
        let station = self.celsius + ZERO_CELSIUS_K;
        let kelvin = station - LAPSE * (elevation - self.elevation);
        Air {
            kelvin,
            delta: self.pressure * pow(kelvin / station, EXPONENT) / SEA_LEVEL_HPA,
        }
    }

    /// The impedance gain of the air at an elevation, in dB. From the station to there, the pressure and the temperature are
    /// multiplied by powers of the same ratio of temperatures: a single logarithm gives both.
    pub fn impedance_gain(&self) -> impl Fn(f64) -> f64 {
        let (elevation, station) = (self.elevation, self.at_elevation(self.elevation));
        let gain = station.impedance_gain();
        move |at| {
            let kelvin = station.kelvin - LAPSE * (at - elevation);
            gain + 10.0 * (EXPONENT - 0.5) * log10(kelvin / station.kelvin)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn the_standard_atmosphere_has_its_known_values() {
        // The ICAO table: 1 000 m, 11 000 m and 15 000 m.
        for (altitude, kelvin, pressure) in [
            (1_000.0, 281.65, 898.75),
            (11_000.0, 216.65, 226.32),
            (15_000.0, 216.65, 120.45),
        ] {
            let air = Air::standard(altitude);
            assert!(
                (air.kelvin - kelvin).abs() < 1e-9
                    && (air.delta * SEA_LEVEL_HPA - pressure).abs() < 0.02,
                "{air:?}"
            );
            assert!((pressure_altitude(air.delta * SEA_LEVEL_HPA) - altitude).abs() < 1e-6);
        }
        assert!((Air::standard(0.0).impedance_gain() - 0.074).abs() < 0.001);
    }

    #[test]
    fn a_standard_station_gives_the_standard_air() {
        let ground = Air::standard(450.0);
        let pressure = ground.delta * SEA_LEVEL_HPA;
        assert!((pressure_of_qnh(SEA_LEVEL_HPA, 450.0) - pressure).abs() < 1e-9);
        let wind = Wind {
            speed: 5.0,
            from: Some(270.0),
        };
        let weather = Weather {
            celsius: ground.celsius(),
            humidity: 70.0,
            pressure,
            wind,
            elevation: 450.0,
        };
        for air in [
            weather.at_pressure_altitude(3_000.0),
            weather.at_elevation(3_000.0),
        ] {
            let standard = Air::standard(3_000.0);
            assert!(
                (air.kelvin - standard.kelvin).abs() < 1e-6
                    && (air.delta - standard.delta).abs() < 1e-9
            );
        }
        for elevation in [-400.0, 0.0, 450.0, 3_000.0] {
            let gain = weather.at_elevation(elevation).impedance_gain();
            assert!((weather.impedance_gain()(elevation) - gain).abs() < 1e-12);
        }
    }

    #[test]
    fn a_wind_from_ahead_adds_to_the_speed() {
        let wind = Wind {
            speed: 10.0,
            from: Some(270.0),
        };
        for (track, airspeed) in [(270.0, 110.0), (90.0, 90.0), (0.0, 10_100f64.sqrt())] {
            assert!((wind.airspeed(100.0, Some(track)) - airspeed).abs() < 1e-9);
        }
        assert!((wind.against(Some(90.0)) + 10.0).abs() < 1e-9);
        assert_eq!(
            (wind.airspeed(100.0, None), wind.against(None)),
            (110.0, 10.0)
        );
    }

    #[test]
    fn a_wind_from_the_side_counts_by_its_two_parts() {
        let wind = Wind {
            speed: 10.0,
            from: Some(30.0),
        };
        // 105 m/s to the east and 8.66 to the north.
        assert!((wind.airspeed(100.0, Some(90.0)) - 11_100f64.sqrt()).abs() < 1e-9);
        // 30° from the track: by the law of cosines.
        let expected = (10_100.0 + 2_000.0 * (PI / 6.0).cos()).sqrt();
        assert!((wind.airspeed(100.0, Some(60.0)) - expected).abs() < 1e-9);
        assert!((wind.against(Some(90.0)) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_density_is_the_pressure_over_the_temperature() {
        let air = Air {
            kelvin: 1.25 * SEA_LEVEL_K,
            delta: 0.5,
        };
        assert!((air.sigma() - 0.4).abs() < 1e-12);
    }
}
