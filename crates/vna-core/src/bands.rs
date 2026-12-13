//! Band presets, as DipStick's own list (vna_modules/dt_analyzer.c, Region 2 edges).

pub struct Band {
    pub name: &'static str,
    pub lo_hz: u32,
    pub hi_hz: u32,
}

const fn b(lo_hz: u32, hi_hz: u32, name: &'static str) -> Band {
    Band { name, lo_hz, hi_hz }
}

pub const BANDS: &[Band] = &[
    b(1_800_000, 2_000_000, "160m"),
    b(3_500_000, 4_000_000, "80m"),
    b(5_330_500, 5_406_500, "60m"),
    b(7_000_000, 7_300_000, "40m"),
    b(10_100_000, 10_150_000, "30m"),
    b(14_000_000, 14_350_000, "20m"),
    b(18_068_000, 18_168_000, "17m"),
    b(21_000_000, 21_450_000, "15m"),
    b(24_890_000, 24_990_000, "12m"),
    b(26_965_000, 27_405_000, "CB"),
    b(28_000_000, 29_700_000, "10m"),
    b(50_000_000, 54_000_000, "6m"),
    b(118_000_000, 137_000_000, "Airband"),
    b(144_000_000, 148_000_000, "2m"),
    b(151_820_000, 154_600_000, "MURS"),
    b(156_000_000, 162_025_000, "Marine"),
    b(222_000_000, 225_000_000, "1.25m"),
    b(420_000_000, 450_000_000, "70cm"),
    b(433_050_000, 434_790_000, "LoRa 433"),
    b(462_550_000, 467_725_000, "GMRS/FRS"),
    b(863_000_000, 870_000_000, "LoRa 868"),
    b(902_000_000, 928_000_000, "33cm / LoRa 915"),
    b(1_240_000_000, 1_300_000_000, "23cm"),
];

impl Band {
    /// The sweep DipStick uses for a band: the band plus half its width either side.
    pub fn view(&self) -> (u32, u32) {
        let m = (self.hi_hz - self.lo_hz) / 2;
        (self.lo_hz.saturating_sub(m), self.hi_hz + m)
    }
}
