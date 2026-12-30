//! Decode the cropped pixels in memory. No file, network or camera access.
use crate::Image;

pub fn scan(image: &Image) -> Vec<String> {
    scan_region(image, [0, 0, image.width, image.height])
}

/// Read the selection directly from the immutable screen. Ignore pixels
/// outside the chosen rectangle, including codes on adjacent windows.
pub fn scan_region(image: &Image, [left, top, w, h]: [usize; 4]) -> Vec<String> {
    if w.min(h) < 21
        || left.saturating_add(w) > image.width
        || top.saturating_add(h) > image.height
        || image
            .width
            .checked_mul(image.height)
            .and_then(|n| n.checked_mul(3))
            != Some(image.rgb.len())
    {
        return vec![];
    }
    // Limit scratch memory on very large Retina selections. Add a quiet
    // margin so the finders can touch the user's crop boundary.
    let stride = w.max(h).div_ceil(4096);
    let margin = 12;
    let width = w.div_ceil(stride) + 2 * margin;
    let height = h.div_ceil(stride) + 2 * margin;
    let mut gray = vec![255u8; width * height];
    let rows = image.rgb.chunks_exact(3 * image.width).skip(top).take(h);
    for (y, full) in rows.step_by(stride).enumerate() {
        let row = &full[left * 3..(left + w) * 3];
        let start = (margin + y) * width + margin;
        for (x, px) in row.chunks_exact(3).step_by(stride).enumerate() {
            gray[start + x] =
                ((77 * u16::from(px[0]) + 150 * u16::from(px[1]) + 29 * u16::from(px[2])) >> 8)
                    as u8;
        }
    }
    let mut decoder = quircs::Quirc::new();
    let mut found = Vec::new();
    for inverted in [false, true] {
        if inverted {
            for row in gray
                .chunks_exact_mut(width)
                .skip(margin)
                .take(height - 2 * margin)
            {
                for v in &mut row[margin..width - margin] {
                    *v = 255 - *v;
                }
            }
        }
        for code in decoder.identify(width, height, &gray).flatten() {
            if let Ok(data) = code.decode()
                && let Ok(text) = String::from_utf8(data.payload)
                && !text.trim().is_empty()
                && !found.contains(&text)
            {
                found.push(text);
            }
        }
    }
    found
}

/// Only complete web addresses may be passed on to the platform URL parser.
/// Preserve the original payload separately for Copy, including whitespace.
pub fn web_address(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.chars().any(|c| c.is_control() || c.is_whitespace() ||
        matches!(c, '\\' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')) {
        return None;
    }
    let (scheme, rest) = if text
        .get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("www."))
    {
        ("https", text)
    } else {
        text.split_once("://")?
    };
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '%']) {
        return None;
    }
    let (host, suffix) = if let Some(ip) = authority.strip_prefix('[') {
        let (address, suffix) = ip.split_once(']')?;
        address.parse::<std::net::Ipv6Addr>().ok()?;
        (address, suffix)
    } else {
        let (host, suffix) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
        if host.trim_end_matches('.').split('.').any(|part| {
            part.is_empty()
                || part.starts_with('-')
                || part.ends_with('-')
                || !part.chars().all(|c| c.is_alphanumeric() || c == '-')
        }) {
            return None;
        }
        (host, suffix)
    };
    if host.is_empty() || host.eq_ignore_ascii_case("www.") {
        return None;
    }
    if !suffix.is_empty() {
        let port = suffix.strip_prefix(':')?;
        if !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().ok()? == 0 {
            return None;
        }
    }
    Some(format!("{scheme}://{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offers_only_unambiguous_web_links() {
        assert_eq!(
            web_address(" HTTPS://example.org:443/a?x=2#part\n").as_deref(),
            Some("https://example.org:443/a?x=2#part")
        );
        assert_eq!(
            web_address("www.example.com").as_deref(),
            Some("https://www.example.com")
        );
        assert!(web_address("http://[::1]:8080/help").is_some());
        assert!(web_address("https://例子.中国/测试").is_some());
        for text in [
            "hello",
            "WIFI:S:demo;;",
            "mailto:a@b.com",
            "file:///etc/hosts",
            "javascript:alert(1)",
            "myapp://open",
            "http://",
            "http:///bad",
            "https://www.",
            "https://:90",
            "https://host:65536",
            "https://example.org@evil.test",
            "https://a%40b.test",
            "https://a.test\\b",
            "https://a.test/\u{202e}url",
            "https://a.test/\nurl",
            "https://bad host",
        ] {
            assert_eq!(web_address(text), None, "{text:?}");
        }
    }
}
