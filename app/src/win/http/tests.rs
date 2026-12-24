use super::*;

#[test]
fn select_request_under_caret() {
    let file = "GET https://example.org/a\n###\nPOST https://example.org/b\n";
    assert_eq!(request_at(file, 0).unwrap().method, "GET");
    assert_eq!(request_at(file, 2).unwrap().method, "POST");
    assert!(request_at("", 0).is_none());
    assert!(is_http(Path::new("requests.REST")));
    assert!(!is_http(Path::new("requests.http.txt")));
}
