//! Fixed test matrices from a separate encoder, QR version 2, EC level M.
use snaploom::{Image, qr::scan};
const URL: [u32; 25] = [
    0x1fd5d7f, 0x1056f41, 0x174bc5d, 0x174695d, 0x175de5d, 0x1054041, 0x1fd557f, 0x19b00,
    0x1a59aed, 0x8a343b, 0x1f3a47, 0x60611d, 0x1d6ed79, 0x11f892c, 0xd1337a, 0x11fd499, 0x1ffaf64,
    0x1517700, 0x1d53f7f, 0x191d141, 0xbf3a5d, 0x1f6b75d, 0xd63f5d, 0x568641, 0x1fe517f,
];
const TEXT: [u32; 25] = [
    0x1fcb97f, 0x1053f41, 0x1740e5d, 0x1744d5d, 0x175c45d, 0x1043441, 0x1fd557f, 0x19700,
    0x1a5b8ed, 0x2f6592, 0x19331df, 0xb68199, 0xe6516a, 0x127dfb0, 0x16f295e, 0x179cdb5, 0x5fd274,
    0x1714700, 0x95677f, 0x51ef41, 0x3f665d, 0x1de835d, 0xa6475d, 0x30f841, 0x1fe0f7f,
];

fn render(codes: &[([u32; 25], bool)]) -> Image {
    let width = codes.len() * 160;
    let mut rgb = Vec::new();
    for y in 0..125 {
        for (code, inverted) in codes {
            for x in 0..160 {
                let black = x < 125 && ((code[y / 5] >> (x / 5)) & 1 == 1) != *inverted;
                rgb.extend_from_slice(if black {
                    &[12, 24, 46]
                } else {
                    &[250, 250, 250]
                });
            }
        }
    }
    Image {
        width,
        height: 125,
        rgb,
    }
}

#[test]
fn reads_both_polarities_and_tightly_cropped_codes() {
    for inverted in [false, true] {
        let image = render(&[(URL, inverted)]).crop(0, 0, 125, 125);
        assert_eq!(scan(&image), ["https://example.org/qr"]);
    }
}
#[test]
fn recognizes_multiple_payloads_and_skips_duplicate_codes() {
    let image = render(&[(URL, false), (TEXT, false), (TEXT, false)]);
    let mut results = scan(&image);
    results.sort();
    assert_eq!(results, ["https://example.org/qr", "你好，Snaploom"]);
}
#[test]
fn no_result_for_empty_or_partial_screenshot() {
    let image = render(&[(URL, false)]);
    assert!(scan(&image.crop(0, 0, 65, 125)).is_empty());
    assert!(scan(&image.crop(125, 0, 32, 32)).is_empty());
}

#[test]
fn ignores_codes_outside_the_selection() {
    let image = render(&[(URL, false), (TEXT, false)]);
    assert_eq!(
        snaploom::qr::scan_region(&image, [160, 0, 125, 125]),
        ["你好，Snaploom"]
    );
    assert!(snaploom::qr::scan_region(&image, [usize::MAX, 0, 125, 125]).is_empty());
}
