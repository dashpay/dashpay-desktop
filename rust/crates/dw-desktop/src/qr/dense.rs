//! Dense codes (version 16 and up) photographed off a bright screen, and pictures full of codes.
//! This is `rxing`'s port of ZXing-C++'s detector, which follows a code's shape with every
//! alignment pattern; its classic `QRCodeReader` uses one, and fails on the slight curve a phone's
//! lens gives the code.
//!
//! The steps are those of `rxing`'s `QrReader`, and read the same codes. Its loops are here
//! because they have no limit, and take long on some pictures.

use std::collections::HashSet;

use image::GrayImage;
use rxing::common::cpp_essentials::{
    ConcentricPattern, FixedPattern, IsPattern, LocateConcentricPattern, PatternView,
};
use rxing::common::{BitMatrix, DetectorRXingResult, HybridBinarizer};
use rxing::qrcode::cpp_port::decoder::Decode;
use rxing::qrcode::cpp_port::detector::{GenerateFinderPatternSets, SampleQR};
use rxing::{
    BarcodeFormat, Binarizer, Luma8LuminanceSource, Point, RXingResult, RXingResultMetadataType,
};

use super::PlacedText;

/// Most finder patterns looked at: over 3000 codes in one picture.
const MAX_FINDERS: usize = 10_000;
/// Comparisons of a finder candidate with the patterns found so far, at most.
const MAX_COMPARISONS: usize = 300_000_000;
/// The work on sets of three patterns that turn out not to be a code, at most, in modules sampled.
/// Grainy photos and sheets of 2500 codes take under 3 million.
const MAX_WASTED_MODULES: usize = 10_000_000;
/// What a set costs that is dropped before its modules are sampled.
const SET_COST: usize = 1_000;

/// The codes in `luma`.
pub fn decode(luma: GrayImage) -> Vec<PlacedText> {
    let (width, height) = luma.dimensions();
    let Ok(source) = Luma8LuminanceSource::new(luma.into_raw(), width, height) else {
        return Vec::new();
    };
    let binarizer = HybridBinarizer::new(source);
    let Ok(image) = binarizer.get_black_matrix() else {
        return Vec::new();
    };

    let mut finders = finder_patterns(image);
    let place = |finder: &ConcentricPattern| (finder.p.x.to_bits(), finder.p.y.to_bits());
    let mut used = HashSet::new();
    let mut wasted = 0;
    let mut codes = Vec::new();
    for set in GenerateFinderPatternSets(&mut finders) {
        if wasted > MAX_WASTED_MODULES {
            break;
        }
        let places = [&set.bl, &set.tl, &set.tr].map(place);
        if places.iter().any(|place| used.contains(place)) {
            continue;
        }
        wasted += SET_COST;
        let Ok(sampled) = SampleQR(image, &set) else {
            continue;
        };
        let modules = sampled.getBits().width() * sampled.getBits().height();
        let Some(decoded) = Decode(sampled.getBits()).ok().filter(|d| d.isValid()) else {
            wasted += modules as usize;
            continue;
        };
        used.extend(places);
        codes.push(RXingResult::with_decoder_result(
            decoded,
            sampled.getPoints(),
            BarcodeFormat::QR_CODE,
        ));
    }
    codes
        .into_iter()
        // One part of a message split over several codes, which rqrr refuses too: a payment link
        // cut inside its amount would read as a smaller one.
        .filter(|code| {
            !code
                .getRXingResultMetadata()
                .contains_key(&RXingResultMetadataType::STRUCTURED_APPEND_SEQUENCE)
        })
        .map(|code| {
            let points = code.getRXingResultPoints().iter();
            let corners: Vec<_> = points.map(|p| (p.y, p.x)).collect();
            let rounded = |(y, x): &(f32, f32)| (y.round() as i32, x.round() as i32);
            PlacedText {
                corner: corners.iter().map(rounded).min().unwrap_or((0, 0)),
                center: super::center(&corners),
                text: code.getText().to_owned(),
            }
        })
        .collect()
}

/// `rxing`'s `FindFinderPatterns`: the 1:1:3:1:1 bars in every third row that are a pattern in the
/// other directions too.
fn finder_patterns(image: &BitMatrix) -> Vec<ConcentricPattern> {
    const PATTERN: [u16; 5] = [1, 1, 3, 1, 1];
    let mut found: Vec<ConcentricPattern> = Vec::new();
    let mut comparisons = 0;
    // The row's runs, light and dark in turn from a light one, and where the first bar of the
    // five looked at starts.
    let mut runs: Vec<u32> = Vec::new();
    for y in (2..image.height()).step_by(3) {
        read_runs(image, y, &mut runs);
        let mut first = 1;
        let mut start = runs[0];
        // The last run is light, after the last bar.
        while first + 5 < runs.len() {
            let bars = &runs[first..first + 5];
            let quiet = (first > 1).then(|| runs[first - 1]);
            if !looks_like_finder(bars, quiet) {
                start += bars[0] + bars[1];
                first += 2;
                continue;
            }
            let center = Point {
                x: (start + bars[0] + bars[1]) as f32 + bars[2] as f32 / 2.0,
                y: y as f32 + 0.5,
            };
            comparisons += found.len();
            let inside = found
                .iter()
                .any(|old| Point::distance(center, old.p) < old.size as f32 / 2.0);
            if !inside {
                let range = bars.iter().sum::<u32>() as i32 * 3;
                found.extend(LocateConcentricPattern::<true, 5, 7>(
                    image, &PATTERN, center, range,
                ));
                if found.len() == MAX_FINDERS {
                    return found;
                }
            }
            if comparisons > MAX_COMPARISONS {
                return found;
            }
            start += bars[..4].iter().sum::<u32>();
            first += 4;
        }
    }
    found
}

fn looks_like_finder(bars: &[u32], quiet: Option<u32>) -> bool {
    if bars[2] < 3 || bars[2] < 2 * bars[0].max(bars[4]) || bars[2] < bars[1].max(bars[3]) {
        return false;
    }
    let mut widths = [0; 5];
    for (width, bar) in widths.iter_mut().zip(bars) {
        let Ok(bar) = u16::try_from(*bar) else {
            return false;
        };
        *width = bar;
    }
    IsPattern::<true, 5, 7, false>(
        &PatternView::from_slice(&widths),
        &FixedPattern::new([1, 1, 3, 1, 1]),
        Some(quiet.map_or(f32::MAX, |quiet| quiet as f32)),
        0.1,
        0.0,
        0.0,
    ) != 0.0
}

/// The lengths of the light and dark runs of row `y`, first and last a light one.
fn read_runs(image: &BitMatrix, y: u32, runs: &mut Vec<u32>) {
    runs.clear();
    let row = image.getRow(y);
    let (mut dark, mut length) = (false, 0);
    for x in 0..row.get_size() {
        if row.get(x) != dark {
            runs.push(length);
            (dark, length) = (!dark, 0);
        }
        length += 1;
    }
    runs.push(length);
    if dark {
        runs.push(0);
    }
}
