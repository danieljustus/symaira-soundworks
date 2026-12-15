import CoreGraphics
import Foundation
import Testing

@testable import VoiceApp
@testable import VoiceKit

@Test func pauseLabelCentreStaysInsideTheVisiblePartOfTheGap() {
    let full = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: 100, y: 0, width: 80, height: 20), viewportWidth: 500, labelWidth: 36, marked: false)
    #expect(full == PauseLabelPlacement(x: 140, position: .inside))

    // The left part of the pause is scrolled out; the label centre moves into the visible part.
    let left = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: -60, y: 0, width: 100, height: 20), viewportWidth: 500, labelWidth: 30, marked: false)
    #expect(left?.position == .inside)
    #expect(left?.x == 18)

    // The right part of the pause is scrolled out.
    let right = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: 450, y: 0, width: 100, height: 20), viewportWidth: 500, labelWidth: 30, marked: false)
    #expect(right?.position == .inside)
    #expect(right?.x == 482)

    // Too little of the gap is visible for the whole label: nothing is drawn.
    let cut = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: -95, y: 0, width: 100, height: 20), viewportWidth: 500, labelWidth: 30, marked: false)
    #expect(cut == nil)
}

@Test func pauseLabelAboveAMarkedGapStaysVisible() {
    let above = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: 100, y: 0, width: 20, height: 20), viewportWidth: 500, labelWidth: 40, marked: true)
    #expect(above == PauseLabelPlacement(x: 110, position: .above))

    let edge = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: 490, y: 0, width: 20, height: 20), viewportWidth: 500, labelWidth: 40, marked: true)
    #expect(edge?.position == .above)
    #expect(edge?.x == 477)

    let unmarked = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: 100, y: 0, width: 20, height: 20), viewportWidth: 500, labelWidth: 40, marked: false)
    #expect(unmarked == nil)

    let offscreen = TimelineRenderer.pauseLabelPlacement(
        gap: CGRect(x: 520, y: 0, width: 20, height: 20), viewportWidth: 500, labelWidth: 40, marked: true)
    #expect(offscreen == nil)
}

@Test func scriptRowValueNamesStatusAndLengthAndLengthIsNotAClock() {
    let missing = ScriptRowText.accessibilityValue(status: .missing, seconds: 1.1)
    #expect(missing.contains(L("Not rendered")))
    #expect(missing.contains(ScriptRowText.length(seconds: 1.1)))
    #expect(!missing.contains(":"))

    #expect(ScriptRowText.accessibilityValue(status: .review, seconds: 0.5).contains(L("Review")))
    #expect(ScriptRowText.accessibilityValue(status: .bad, seconds: 2).contains(L("Differs")))
    #expect(ScriptRowText.accessibilityValue(status: .ok, seconds: 2).contains(L("Rendered")))

    let length = ScriptRowText.length(seconds: 1.1)
    #expect(length.hasSuffix(" s"))
    #expect(!length.contains(":"))
    #expect(length == String(format: L("%.1f s"), locale: .current, 1.1))
}
