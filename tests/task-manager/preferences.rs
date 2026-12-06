use super::*;

#[test]
fn preferences_round_trip_every_page_and_rate() {
    for page in Page::ALL {
        for rate in Rate::ALL {
            let preferences = Preferences {
                start_page: page,
                rate,
                grouped: false,
                topmost: true,
                acrylic: false,
                all_history: true,
                local_history: true,
                minimize_on_use: true,
                hide_when_minimized: true,
                confirm_efficiency: true,
                theme: Theme::Dark,
            };
            assert_eq!(Preferences::decode(preferences.encode()), preferences);
        }
    }
    assert_eq!(
        Preferences::decode([0, 7, 3, 15, 2]),
        Preferences::default()
    );
    assert_eq!(
        Preferences::decode([1, 255, 255, 5, 255]),
        Preferences::default()
    );
}
