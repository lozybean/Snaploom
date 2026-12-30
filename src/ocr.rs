//! Convert Vision's normalized, bottom-left text boxes to reading order.
pub struct Fragment {
    pub text: String,
    pub left: f64,
    pub center_y: f64,
    pub height: f64,
}

pub fn reading_order(mut boxes: Vec<Fragment>) -> String {
    boxes.retain(|b| !b.text.trim().is_empty());
    boxes.sort_by(|a, b| b.center_y.total_cmp(&a.center_y));
    let mut text = String::new();
    let mut remaining = boxes.as_mut_slice();
    while let Some(first) = remaining.first() {
        // Compare against one baseline so a chain of slightly offset fragments
        // cannot join neighboring rows of a table.
        let count = 1 + remaining[1..]
            .iter()
            .take_while(|b| (first.center_y - b.center_y).abs() <= first.height.min(b.height) * 0.5)
            .count();
        let (row, next) = remaining.split_at_mut(count);
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        if !text.is_empty() {
            text.push('\n');
        }
        for (i, b) in row.iter().enumerate() {
            if i != 0 {
                text.push(' ');
            }
            text.push_str(b.text.trim());
        }
        remaining = next;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    fn part(text: &str, left: f64, center_y: f64) -> Fragment {
        Fragment {
            text: text.into(),
            left,
            center_y,
            height: 0.04,
        }
    }
    #[test]
    fn preserves_reading_order_for_mixed_text() {
        let text = reading_order(vec![
            part(" ID 007 ", 0.68, 0.73),
            part("第二行", 0.15, 0.55),
            part("订单", 0.09, 0.72),
            part("标题", 0.1, 0.93),
            part("第二行", 0.15, 0.49),
        ]);
        assert_eq!(text, "标题\n订单 ID 007\n第二行\n第二行");
    }
    #[test]
    fn ignores_empty_recognitions() {
        assert_eq!(reading_order(vec![part(" \n ", 0., 0.)]), "");
        assert_eq!(reading_order(vec![]), "");
    }
    #[test]
    fn does_not_merge_adjacent_lines() {
        assert_eq!(
            reading_order(vec![
                part("1", 0., 0.85),
                part("a", 0.5, 0.835),
                part("2", 0., 0.82)
            ]),
            "1 a\n2"
        );
    }
}
