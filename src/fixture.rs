use super::*;

pub const AVC: &[u8] = &[
    1, 100, 0, 42, 255, 225, 0, 5, 103, 100, 0, 42, 128, 1, 0, 2, 104, 192,
];
pub const IDR: &[u8] = &[0, 0, 0, 2, 0x65, 0xb8];
pub const P: &[u8] = &[0, 0, 0, 2, 0x41, 0xe0];

pub fn format(generation: u64, mask: u8) -> Result<Format, Error> {
    let audio = std::array::from_fn(|i| (mask & (1 << i) != 0).then_some([0x11, 0x90]));
    Format::new(Key::new(generation, 1), [1920, 1080], AVC, audio)
}

pub fn video(generation: u64, second: i64, idr: bool) -> Sample<'static> {
    let start = Time(second * SECOND);
    Sample::new(
        Key::new(generation, 1),
        Track::Video,
        start,
        start,
        SECOND,
        if idr { IDR } else { P },
    )
}

pub fn at(n: i64) -> Time {
    Time(n * SECOND)
}

pub fn audio(source: Source, unit: i64, origin: i64) -> Sample<'static> {
    let tick = |i: i64| origin + i * 1024 * SECOND / 48_000;
    let pts = Time(tick(unit));
    let data: &[u8] = match source {
        Source::Game => &[1],
        Source::Microphone => &[2],
        Source::Discord => &[3],
        Source::App1 => &[5],
        Source::App2 => &[6],
    };
    Sample::new(
        Key::new(1, 1),
        Track::Audio(source),
        pts,
        pts,
        tick(unit + 1) - pts.0,
        data,
    )
}

pub fn live(mask: u8) -> Result<Replay, Error> {
    let mut r = Replay::new(Limits::default());
    r.start(format(1, mask)?, Policy::default())?;
    Ok(r)
}
