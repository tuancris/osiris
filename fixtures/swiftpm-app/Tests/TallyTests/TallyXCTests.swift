import XCTest
@testable import Tally

final class TallyXCTests: XCTestCase {
    func testTotalOfNothingIsZero() {
        XCTAssertEqual(total([]), 0)
    }

    func testTotalAddsPrices() {
        XCTAssertEqual(total([1, 2]), 3)
    }

    // Fails on purpose with OSIRIS_FAIL=1, skipped otherwise.
    func testDeliberatelyFails() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["OSIRIS_FAIL"] != nil)
        XCTAssertEqual(total([2, 2]), 5)
    }
}
