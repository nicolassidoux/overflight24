//! The trace of an aircraft over a day, as adsb.lol gives it: a head, and points of 14 values.

use std::fmt;

use anyhow::{Context, Result};

/// The flag of a point whose altitude is geometric.
const GEOMETRIC: u32 = 8;

#[derive(Debug, Default, PartialEq)]
pub struct Trace {
    /// The ICAO address of the aircraft.
    pub address: u32,
    /// Its type designator, such as A20N.
    pub designator: Option<String>,
    /// Its registration, such as D-AINA.
    pub registration: Option<String>,
    /// Whether it says it is a helicopter.
    pub is_rotorcraft: bool,
    pub points: Vec<Point>,
}

/// A number that may be absent, in four bytes: a month around an airport holds tens of millions of points.
#[derive(Clone, Copy)]
pub struct Reading(f32);

impl Reading {
    pub const NONE: Self = Self(f32::NAN);

    pub fn get(self) -> Option<f64> {
        (!self.0.is_nan()).then(|| f64::from(self.0))
    }
}

impl From<Option<f32>> for Reading {
    fn from(value: Option<f32>) -> Self {
        value.map_or(Self::NONE, Self)
    }
}

impl PartialEq for Reading {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl fmt::Debug for Reading {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.get().fmt(f)
    }
}

/// What an aircraft sent, at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Milliseconds since 1970.
    pub ms: i64,
    pub lat: f64,
    pub lon: f64,
    pub on_ground: bool,
    /// In feet.
    pub pressure_altitude: Reading,
    /// In feet, over the ellipsoid.
    pub geometric_altitude: Reading,
    /// In knots.
    pub ground_speed: Reading,
    /// In degrees from the true north; unknown on the ground.
    pub track: Reading,
    /// In feet a minute.
    pub vertical_rate: Reading,
    /// Up to eight characters, spaces after them; zero when absent.
    pub callsign: u64,
}

/// Reads a trace; refuses an address that is not one of ICAO.
pub fn read(json: &[u8]) -> Result<Trace> {
    let mut json = Json {
        text: json,
        at: 0,
        category: None,
    };
    let head = json.head();
    let head = head.with_context(|| format!("a trace is not readable, at byte {}", json.at))?;
    let address = u32::from_str_radix(&head.icao, 16)
        .ok()
        .filter(|_| head.icao.len() == 6);
    let address = address.with_context(|| format!("a trace has the address `{}`", head.icao))?;
    Ok(Trace {
        address,
        designator: head.designator,
        registration: head.registration,
        is_rotorcraft: json.category == Some(ROTORCRAFT),
        points: head.points,
    })
}

/// The category an aircraft sends if it is a helicopter.
const ROTORCRAFT: &[u8] = b"A7";

struct Head {
    icao: String,
    designator: Option<String>,
    registration: Option<String>,
    points: Vec<Point>,
}

/// The powers of ten by which a number of fifteen digits at most is divided.
const TENS: [f64; 16] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
];

/// A JSON text, read from its start to its end. A library that reads any JSON takes twice the time, and a month holds
/// billions of points. What is not of the shape expected gives `None`; what does not serve is passed over, not checked,
/// and a key written with escapes is not recognised.
struct Json<'a> {
    text: &'a [u8],
    at: usize,
    /// The first the aircraft sends.
    category: Option<&'a [u8]>,
}

impl<'a> Json<'a> {
    fn head(&mut self) -> Option<Head> {
        let (mut icao, mut designator, mut registration) = (None, None, None);
        let (mut timestamp, mut points) = (None, None);
        self.object(|json, key| {
            match key {
                b"icao" => icao = Some(json.string()?),
                b"timestamp" => timestamp = Some(json.number()?),
                b"t" => designator = json.unless_null(Self::string)?,
                b"r" => registration = json.unless_null(Self::string)?,
                // The timestamp is written before the points.
                b"trace" => points = Some(json.points(timestamp?)?),
                _ => json.pass()?,
            }
            Some(())
        })?;
        self.next().is_none().then_some(())?;
        Some(Head {
            icao: icao?,
            designator,
            registration,
            points: points?,
        })
    }

    fn points(&mut self, timestamp: f64) -> Option<Vec<Point>> {
        // A point takes some 175 bytes: the list seldom grows.
        let mut points = Vec::with_capacity(self.text.len() / 128);
        self.expect(b'[')?;
        if self.next()? == b']' {
            self.at += 1;
            return Some(points);
        }
        loop {
            points.push(self.point(timestamp)?);
            if self.is_last(b']')? {
                return Some(points);
            }
        }
    }

    fn point(&mut self, timestamp: f64) -> Option<Point> {
        self.expect(b'[')?;
        let seconds = self.number()?;
        self.expect(b',')?;
        let lat = self.number()?;
        self.expect(b',')?;
        let lon = self.number()?;
        self.expect(b',')?;
        let on_ground = self.next()? == b'"';
        let altitude = if on_ground {
            if self.raw_string()? != b"ground" {
                return None;
            }
            None
        } else {
            self.reading()?
        };
        self.expect(b',')?;
        let ground_speed = self.reading()?;
        self.expect(b',')?;
        let track = self.reading()?;
        self.expect(b',')?;
        let flags = self.unless_null(Self::flags)?;
        self.expect(b',')?;
        let vertical_rate = self.reading()?;
        self.expect(b',')?;
        let callsign = self.unless_null(Self::callsign)?.unwrap_or(0);
        self.expect(b',')?;
        self.pass()?;
        self.expect(b',')?;
        let geometric_altitude = self.reading()?;
        for _ in 0..3 {
            self.expect(b',')?;
            self.pass()?;
        }
        self.expect(b']')?;
        let is_pressure = flags.is_some_and(|flags| flags & GEOMETRIC == 0);
        Some(Point {
            ms: ((timestamp + seconds) * 1000.0).round() as i64,
            lat,
            lon,
            on_ground,
            pressure_altitude: altitude.filter(|_| is_pressure).into(),
            geometric_altitude: geometric_altitude.into(),
            ground_speed: ground_speed.into(),
            // On the ground, the value is the heading.
            track: track.filter(|_| !on_ground).into(),
            vertical_rate: vertical_rate.filter(|_| flags.is_some()).into(),
            callsign,
        })
    }

    fn flags(&mut self) -> Option<u32> {
        let value = self.number()?;
        let flags = value as u32;
        (f64::from(flags) == value).then_some(flags)
    }

    /// The callsign and, the first time, the category: the only details of a point that serve.
    fn callsign(&mut self) -> Option<u64> {
        self.expect(b'{')?;
        if self.next()? == b'}' {
            self.at += 1;
            return Some(0);
        }
        let mut callsign = 0;
        loop {
            let key = self.raw_string()?;
            self.expect(b':')?;
            if key == b"flight" {
                let text = self.unless_null(Self::string)?;
                callsign = text.map_or(0, |text| packed(text.trim()));
                let start = self.at;
                if self.leaves_object() {
                    if self.category.is_none() {
                        self.category = category(&self.text[start..self.at]);
                    }
                    return Some(callsign);
                }
            } else if key == b"category" && self.category.is_none() {
                self.category = self.unless_null(Self::raw_string)?;
            } else {
                self.pass()?;
            }
            if self.is_last(b'}')? {
                return Some(callsign);
            }
        }
    }

    /// Passes over what is left of an object, if it holds no other and no escape: its end is then the first brace out of
    /// quotes. The bytes are looked at by blocks, which the compiler takes several at once: a quarter of the points have
    /// some hundreds of bytes of details.
    fn leaves_object(&mut self) -> bool {
        const BLOCK: usize = 32;
        let mut quotes = 0;
        for (i, block) in self.text[self.at..].chunks(BLOCK).enumerate() {
            let (mut braces, mut others, mut of_block) = (0, 0, 0);
            for byte in block {
                braces |= u8::from(*byte == b'}');
                others |= u8::from(*byte == b'{') | u8::from(*byte == b'\\');
                of_block ^= u8::from(*byte == b'"');
            }
            if braces == 0 && others == 0 {
                quotes ^= of_block;
                continue;
            }
            // This block holds a brace or an escape: the first one gives the answer.
            for (k, byte) in block.iter().enumerate() {
                match byte {
                    b'}' if quotes == 0 => {
                        self.at += i * BLOCK + k + 1;
                        return true;
                    }
                    b'}' | b'{' | b'\\' => return false,
                    b'"' => quotes ^= 1,
                    _ => {}
                }
            }
        }
        false
    }

    /// Reads an object: `value` reads what follows each key.
    fn object(&mut self, mut value: impl FnMut(&mut Self, &[u8]) -> Option<()>) -> Option<()> {
        self.expect(b'{')?;
        if self.next()? == b'}' {
            self.at += 1;
            return Some(());
        }
        loop {
            let key = self.raw_string()?;
            self.expect(b':')?;
            value(self, key)?;
            if self.is_last(b'}')? {
                return Some(());
            }
        }
    }

    /// The next byte that is not a space, left to read.
    #[inline(always)]
    fn next(&mut self) -> Option<u8> {
        while matches!(self.text.get(self.at)?, b' ' | b'\n' | b'\r' | b'\t') {
            self.at += 1;
        }
        Some(self.text[self.at])
    }

    #[inline(always)]
    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.next()? == byte).then(|| self.at += 1)
    }

    /// Whether a value is followed by the end of its list, and not by a comma.
    fn is_last(&mut self, end: u8) -> Option<bool> {
        let byte = self.next()?;
        self.at += 1;
        (byte == end || byte == b',').then_some(byte == end)
    }

    #[inline(always)]
    fn unless_null<T>(&mut self, value: impl Fn(&mut Self) -> Option<T>) -> Option<Option<T>> {
        if self.next()? != b'n' {
            return value(self).map(Some);
        }
        self.null().map(|()| None)
    }

    #[inline(always)]
    fn null(&mut self) -> Option<()> {
        self.text[self.at..].starts_with(b"null").then_some(())?;
        self.at += 4;
        Some(())
    }

    #[inline(always)]
    fn reading(&mut self) -> Option<Option<f32>> {
        Some(self.unless_null(Self::number)?.map(|value| value as f32))
    }

    /// The digits from here on, added at the end of `whole`, and how many they are.
    #[inline(always)]
    fn digits(&mut self, whole: &mut u64) -> usize {
        let start = self.at;
        while let Some(byte @ b'0'..=b'9') = self.text.get(self.at) {
            *whole = whole.wrapping_mul(10).wrapping_add(u64::from(byte - b'0'));
            self.at += 1;
        }
        self.at - start
    }

    #[inline(always)]
    fn number(&mut self) -> Option<f64> {
        let is_negative = self.next()? == b'-';
        let start = self.at;
        self.at += usize::from(is_negative);
        let mut whole = 0;
        let before = self.digits(&mut whole);
        let mut after = 0;
        if self.text.get(self.at) == Some(&b'.') {
            self.at += 1;
            after = self.digits(&mut whole);
            (after > 0).then_some(())?;
        }
        (before > 0).then_some(())?;
        if before + after >= TENS.len() || matches!(self.text.get(self.at), Some(b'e' | b'E')) {
            return self.long_number(start);
        }
        // Both are exact: the quotient is the nearest to what is written.
        let value = whole as f64 / TENS[after];
        Some(if is_negative { -value } else { value })
    }

    /// A number of many digits or with an exponent.
    #[cold]
    fn long_number(&mut self, start: usize) -> Option<f64> {
        while let Some(b'0'..=b'9' | b'+' | b'-' | b'e' | b'E') = self.text.get(self.at) {
            self.at += 1;
        }
        let text = std::str::from_utf8(&self.text[start..self.at]).ok()?;
        text.parse().ok().filter(|value: &f64| value.is_finite())
    }

    /// What is between two quotes, as written.
    #[inline(always)]
    fn raw_string(&mut self) -> Option<&'a [u8]> {
        self.expect(b'"')?;
        let start = self.at;
        loop {
            match self.text.get(self.at)? {
                b'"' => break,
                b'\\' => self.at += 2,
                _ => self.at += 1,
            }
        }
        self.at += 1;
        Some(&self.text[start..self.at - 1])
    }

    fn string(&mut self) -> Option<String> {
        let raw = self.raw_string()?;
        // An escape is to be decoded, and a control character refused.
        if raw.iter().any(|byte| *byte == b'\\' || *byte < b' ') {
            let quoted = &self.text[self.at - raw.len() - 2..self.at];
            return serde_json::from_slice(quoted).ok();
        }
        String::from_utf8(raw.to_vec()).ok()
    }

    /// Passes over a value that does not serve.
    #[inline(always)]
    fn pass(&mut self) -> Option<()> {
        match self.next()? {
            b'n' => self.null(),
            b'"' => self.raw_string().map(drop),
            _ => self.pass_any(),
        }
    }

    /// A number, a list, an object, true or false.
    fn pass_any(&mut self) -> Option<()> {
        let mut depth = 0;
        loop {
            match self.next()? {
                b'"' => drop(self.raw_string()?),
                b'[' | b'{' => {
                    depth += 1;
                    self.at += 1;
                    continue;
                }
                b']' | b'}' if depth > 0 => {
                    depth -= 1;
                    self.at += 1;
                }
                b',' | b':' if depth > 0 => {
                    self.at += 1;
                    continue;
                }
                _ => {
                    let start = self.at;
                    while let Some(b'0'..=b'9' | b'a'..=b'z' | b'E' | b'+' | b'-' | b'.') =
                        self.text.get(self.at)
                    {
                        self.at += 1;
                    }
                    (self.at > start).then_some(())?;
                }
            }
            if depth == 0 {
                return Some(());
            }
        }
    }
}

/// The category in the details of a point, if they hold it.
fn category(details: &[u8]) -> Option<&[u8]> {
    const KEY: &[u8] = b"\"category\":\"";
    let at = details.windows(KEY.len()).position(|text| text == KEY)?;
    details[at + KEY.len()..].split(|byte| *byte == b'"').next()
}

pub fn packed(callsign: &str) -> u64 {
    callsign
        .bytes()
        .take(8)
        .fold(0, |packed, byte| packed << 8 | u64::from(byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(icao: &str, points: &str) -> Result<Trace> {
        read(format!("{{\"icao\":\"{icao}\",\"r\":\"D-X\",\"t\":\"A20N\",\"timestamp\":1000.5,\"trace\":[{points}]}}").as_bytes())
    }

    #[test]
    fn a_helicopter_says_what_it_is() {
        let says = |details: &str| {
            let point = format!("[1,48,11,1500,90,90,0,0,{details},null,null,null,null,null]");
            trace("3c6444", &point).unwrap().is_rotorcraft
        };
        assert!(says(
            r#"{"flight":"OEXLC   ","squawk":"7000","category":"A7","nic":9}"#
        ));
        assert!(says(r#"{"category":"A7","flight":"OEXLC   "}"#));
        assert!(!says(r#"{"flight":"DLH1  ","category":"A3"}"#));
        assert!(!says(r#"{"flight":"DLH1  "}"#) && !says("null"));
    }

    #[test]
    fn the_values_of_a_point_are_read_by_their_place() {
        let flying = r#"[1.25,48.1,11.2,1500,250.3,90.1,0,-640,{"type":"x","flight":"DLH1  "},"adsb_icao",1625,null,null,null]"#;
        let geometric = r#"[2,48,11,1500,null,null,8,null,null,null,null,null,null,null]"#;
        let parked = r#"[3,48,11,"ground",0,12.3,0,null,null,null,null,null,null,null]"#;
        let trace = trace("3c6444", &[flying, geometric, parked].join(",")).unwrap();
        assert_eq!(
            (trace.address, trace.designator.as_deref()),
            (0x3c6444, Some("A20N"))
        );
        assert_eq!(trace.registration.as_deref(), Some("D-X"));
        let point = trace.points[0];
        assert_eq!(
            (point.ms, point.lat, point.lon, point.on_ground),
            (1_001_750, 48.1, 11.2, false)
        );
        assert_eq!(
            (
                point.pressure_altitude.get(),
                point.geometric_altitude.get()
            ),
            (Some(1500.0), Some(1625.0))
        );
        assert_eq!(
            (point.ground_speed, point.track, point.vertical_rate),
            (Some(250.3).into(), Some(90.1).into(), Some(-640.0).into())
        );
        assert_eq!(point.callsign, packed("DLH1"));
        assert_eq!(
            (
                trace.points[1].pressure_altitude.get(),
                trace.points[1].on_ground
            ),
            (None, false)
        );
        assert_eq!(
            (
                trace.points[2].on_ground,
                trace.points[2].track.get(),
                trace.points[2].callsign
            ),
            (true, None, 0)
        );
    }

    #[test]
    fn what_is_not_a_trace_is_refused() {
        assert!(trace("~3c6444", "").is_err());
        assert!(trace("3c64", "").is_err());
        assert!(trace("3c6444", "[1,2,3]").is_err());
        assert!(
            trace(
                "3c6444",
                r#"[1,2,3,"up",null,null,0,null,null,null,null,null,null,null]"#
            )
            .is_err()
        );
        let values = ["1,2,3", &",null".repeat(11)].concat();
        assert!(trace("3c6444", &format!("[{values}]")).is_ok());
        assert!(trace("3c6444", &format!("[{values},null]")).is_err());
        for flags in ["-8", "8.5", "1e10"] {
            let point = format!("[1,2,3,1500,null,null,{flags}{}]", ",null".repeat(7));
            assert!(trace("3c6444", &point).is_err(), "{flags}");
        }
        assert!(trace("3c6444\n", "").is_err());
        for json in [
            r#"{"icao":"3c6444","timestamp":1}"#,
            r#"{"icao":"3c6444","trace":[]}"#,
            r#"{"icao":"3c6444","trace":[],"timestamp":1}"#,
            r#"{"timestamp":1,"trace":[]}"#,
        ] {
            assert!(read(json.as_bytes()).is_err(), "{json}");
        }
    }

    #[test]
    fn a_list_or_details_may_be_empty() {
        assert!(trace("3c6444", "").unwrap().points.is_empty());
        let point = "[1,48,11,1500,1,2,0,3,{ },null,1625,null,null,null]";
        let points = trace("3c6444", point).unwrap().points;
        assert_eq!(points[0].callsign, 0);
        assert_eq!(points[0].geometric_altitude.get(), Some(1625.0));
    }

    #[test]
    fn a_value_that_does_not_serve_has_a_start_and_an_end() {
        let read = |more: &str| {
            let head = r#""icao":"3c6444","timestamp":1,"trace":[]"#;
            read(format!("{{{head},{more}}}").as_bytes())
        };
        for more in [r#""x":1"#, r#""x":[1,{"y":[]}]"#, r#""x":true,"y":"z""#] {
            assert!(read(more).is_ok(), "{more}");
        }
        for more in [r#""x":"#, r#""x":,1"#, r#""x":][1"#, r#""x":[@]"#] {
            assert!(read(more).is_err(), "{more}");
        }
        // Nor is a control character one of a text.
        assert!(read("\"t\":\"A20N\"").is_ok() && read("\"t\":\"A2\u{1}N\"").is_err());
    }

    #[test]
    fn a_callsign_is_its_first_eight_bytes_and_a_reading_may_be_none() {
        assert_eq!(packed("AB1"), 0x41_42_31);
        assert_eq!(packed("ABCDEFGHI"), u64::from_be_bytes(*b"ABCDEFGH"));
        let one = Reading::from(Some(1.0));
        assert!(one == Reading::from(Some(1.0)) && Reading::NONE == Reading::NONE);
        assert!(one != Reading::NONE && one != Reading::from(Some(2.0)));
    }

    #[test]
    fn the_numbers_are_those_that_are_written() {
        let number = |text: &str| {
            Json {
                text: text.as_bytes(),
                at: 0,
                category: None,
            }
            .number()
        };
        for text in [
            "0",
            "-0.0",
            "48.353783",
            "-122.309306",
            "1783468800.123",
            "123456789012345",
            "0.123456789012345",
            "1234567890123456789012",
            "48.35378312345678901",
            "1.5e3",
            "-25E-1",
        ] {
            let value = number(text).map(f64::to_bits);
            assert_eq!(
                value,
                Some(text.parse::<f64>().unwrap().to_bits()),
                "{text}"
            );
        }
        for text in ["", "-", ".5", "1.", "1e", "1e999", "x"] {
            assert_eq!(number(text), None, "{text}");
        }
    }

    #[test]
    fn a_trace_is_read_however_it_is_written() {
        let json = r#" { "icao" : "3c6444" , "x" : [ { "a\"]" : [ ] } , -1.5e3 , true ] , "y" : { } , "t" : null ,
            "timestamp" : 0 , "trace" : [ [ 1 , 48 , 11 , null , null , null , null , 64 ,
            { "nav_modes" : [ "a" , "b" ] , "flight" : "\u0041\"B " } , null , null , null , null , [ ] ] ] } "#;
        let trace = read(json.as_bytes()).unwrap();
        assert_eq!(trace.designator, None);
        assert_eq!(trace.points.len(), 1);
        assert_eq!(trace.points[0].callsign, packed("A\"B"));
        // Without flags, the vertical rate is of an unknown kind.
        assert_eq!(trace.points[0].vertical_rate.get(), None);
        for end in 1..json.trim_end().len() {
            assert!(read(&json.as_bytes()[..end]).is_err(), "cut at {end}");
        }
        assert!(read(format!("{json}x").as_bytes()).is_err());
    }

    #[test]
    fn the_details_after_the_callsign_are_passed_over_to_their_end() {
        let rest = ",\"adsb_icao\",1625,null,null,null]";
        for after in [
            "",
            r#","a":"}","b":1"#,
            r#","a":{"b":"}"},"c":[]"#,
            r#","a":"\"}","b":[1,"]"]"#,
        ] {
            // Their end falls everywhere in a block.
            for length in 0..70 {
                let more = "x".repeat(length);
                let details = format!(r#"{{"flight":"DLH1"{after},"z":"{more}"}}"#);
                let points = format!(
                    "[1,48,11,1500,1,2,0,3,{details}{rest},[2,48,11,1500,1,2,0,3,null{rest}"
                );
                let points = trace("3c6444", &points).unwrap().points;
                assert_eq!(points.len(), 2, "{details}");
                assert_eq!(points[0].callsign, packed("DLH1"));
                assert_eq!(points[0].geometric_altitude.get(), Some(1625.0));
            }
        }
        assert!(
            trace(
                "3c6444",
                r#"[1,48,11,1500,1,2,0,3,{"flight":"DLH1","a":"},null"#
            )
            .is_err()
        );
        // Braces and escapes that the end of a block parts from what they go with.
        for length in 0..70 {
            let more = "x".repeat(length);
            for after in [
                format!(r#""a":"{more}}}","b":1"#),
                format!(r#""a":"{more}","b":"}}""#),
                format!(r#""a":"\"{more}}}","b":1"#),
                format!(r#""a":{{"b":"{more}"}},"c":1"#),
                format!(r#""a":{{"b":"{more}"}},"c":{{}}"#),
            ] {
                let point = format!(r#"[1,48,11,1500,1,2,0,3,{{"flight":"DLH1",{after}}}{rest}"#);
                let points = trace("3c6444", &point).unwrap().points;
                assert_eq!(points[0].geometric_altitude.get(), Some(1625.0), "{point}");
            }
        }
    }
}
