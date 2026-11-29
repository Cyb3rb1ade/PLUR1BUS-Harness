use plur1bus_providers::display::sanitize;

#[test]
fn display_budget_counts_visible_utf16_units() {
    for (budget, expected) in [(0, ""), (1, "A"), (2, "A"), (3, "A🌱"), (4, "A🌱B")] {
        assert_eq!(sanitize("A\u{200b}🌱B", budget), expected);
    }
}
