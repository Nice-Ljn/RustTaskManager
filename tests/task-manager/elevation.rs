use super::*;

#[test]
fn restart_page_round_trips_without_forwarding_arbitrary_arguments() {
    for page in Page::ALL {
        assert_eq!(
            launch_page([format!("--page={}", page as u8).into()]).unwrap(),
            Some(page)
        );
    }
    assert_eq!(launch_page([]).unwrap(), None);
    for args in [
        vec!["--page=8"],
        vec!["--page=-1"],
        vec!["--page=x"],
        vec!["--page=3", "--page=4"],
        vec!["--page=3 & calc.exe"],
        vec!["--other"],
    ] {
        assert!(launch_page(args.into_iter().map(Into::into)).is_err());
    }
}

#[test]
fn elevation_query_reads_the_current_token_without_requesting_elevation() {
    assert!(is_elevated().is_ok());
}
