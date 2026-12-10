import SwiftUI

/// What moves faintly behind a screen, as in the approved mock. Nothing here
/// shows a real relay, address or country.
/// 画面の後ろで薄く動くもの。承認済みのモックと同じ。実際の中継、アドレス、国は出さない。
///
///   map     dotted world map             lock (still), connecting (live)
///   rain    columns of ciphertext        contacts
///   globe   wire globe and a 6-hop path  chat
///   radar   rings and a sweep            local mode
///   scope   grid and two waves           recording
///   rounds  Feistel rounds               mailbox pairing
enum Backdrop {
    case none
    case mapStill
    case mapLive
    case rain
    case globe
    case radar
    case scope
    case rounds
}

/// The mock's canvas: every drawing is laid out on it and scaled to the screen.
/// モックの画面の大きさ。どの絵もこの上に配置し、画面に合わせて拡大する。
private let design = CGSize(width: 390, height: 844)
private let frameSeconds = 1.0 / 12

struct BackdropView: View {
    @Environment(\.accessibilityReduceMotion) private var still
    let kind: Backdrop

    var body: some View {
        switch kind {
        case .none: Color.clear
        case .rain: Rain(still: still).ignoresSafeArea()
        default: drawn.ignoresSafeArea()
        }
    }

    // A still picture when the user asked for less motion. 動きを減らす設定では、止まった絵にする。
    @ViewBuilder private var drawn: some View {
        if still || kind == .mapStill {
            Canvas { context, size in draw(&context, size, 0) }
        } else {
            TimelineView(.animation(minimumInterval: frameSeconds)) { moment in
                Canvas { context, size in draw(&context, size, moment.date.timeIntervalSinceReferenceDate) }
            }
        }
    }

    private func draw(_ context: inout GraphicsContext, _ size: CGSize, _ time: Double) {
        let scale = size.width / design.width
        context.translateBy(x: 0, y: (size.height - design.height * scale) / 2)
        context.scaleBy(x: scale, y: scale)

        switch kind {
        case .mapStill: drawMap(&context, top: 284)
        case .mapLive:
            drawMap(&context, top: 424)
            drawRoute(&context, time)
        case .globe: drawGlobe(&context, time)
        case .radar: drawRadar(&context, time)
        case .scope: drawScope(&context, time)
        case .rounds: drawRounds(&context, time)
        case .none, .rain: break
        }
    }
}

private let green = Term.green

private func label(_ context: inout GraphicsContext, _ text: String, _ point: CGPoint, _ anchor: UnitPoint = .leading) {
    context.draw(Text(text).font(.custom(Term.fontName, fixedSize: 9)).foregroundColor(green), at: point, anchor: anchor)
}

/// 0...1 and back, once per `period`. `period` ごとに、0 から 1 へ行って戻る。
private func pulse(_ time: Double, _ period: Double, _ shift: Double = 0) -> Double {
    0.5 - 0.5 * cos((time + shift) / period * 2 * .pi)
}

/// The point at `part` (0...1) of the way along straight pieces. 折れ線の上の、全長の `part` の位置。
private func along(_ points: [CGPoint], _ part: Double) -> CGPoint {
    let lengths = zip(points, points.dropFirst()).map { hypot($1.x - $0.x, $1.y - $0.y) }
    var left = lengths.reduce(0, +) * CGFloat(part)

    for (index, length) in lengths.enumerated() {
        if left <= length, length > 0 {
            let share = left / length

            return CGPoint(
                x: points[index].x + (points[index + 1].x - points[index].x) * share,
                y: points[index].y + (points[index + 1].y - points[index].y) * share
            )
        }
        left -= length
    }

    return points.last ?? .zero
}

private func polyline(_ points: [CGPoint]) -> Path {
    var path = Path()
    path.addLines(points)

    return path
}

private func square(_ context: inout GraphicsContext, _ centre: CGPoint, _ side: CGFloat, _ color: Color) {
    context.fill(Path(CGRect(x: centre.x - side / 2, y: centre.y - side / 2, width: side, height: side)), with: .color(color))
}

// MARK: the dotted map

private let mapLeft: CGFloat = 19
private let mapStepX: CGFloat = 348.0 / 83
private let mapStepY: CGFloat = 173.0 / 31

private func drawMap(_ context: inout GraphicsContext, top: CGFloat) {
    var dots = Path()
    for (row, line) in dotMapRows.enumerated() {
        for (column, mark) in line.enumerated() where mark == "#" {
            let centre = CGPoint(x: mapLeft + CGFloat(column) * mapStepX, y: top + CGFloat(row) * mapStepY)
            dots.addEllipse(in: CGRect(x: centre.x - 1.2, y: centre.y - 1.2, width: 2.4, height: 2.4))
        }
    }
    context.fill(dots, with: .color(green.opacity(0.14)))
}

// A made-up path across the map: Tor is being reached. 地図の上の、作った経路。Tor へ接続中。
private let routeStops = [
    CGPoint(x: 341, y: 480), CGPoint(x: 273, y: 440), CGPoint(x: 206, y: 460), CGPoint(x: 161, y: 440),
    CGPoint(x: 116, y: 471), CGPoint(x: 169, y: 426), CGPoint(x: 221, y: 446), CGPoint(x: 281, y: 426),
    CGPoint(x: 341, y: 480),
]
private let routeNodes = [0, 2, 4, 6]

private func drawRoute(_ context: inout GraphicsContext, _ time: Double) {
    context.stroke(polyline(routeStops), with: .color(green.opacity(0.4)), style: StrokeStyle(lineWidth: 1, dash: [3, 4]))
    for (order, stop) in routeNodes.enumerated() {
        square(&context, routeStops[stop], 5, green.opacity(0.1 + 0.3 * pulse(time, 2, Double(order) * 0.5)))
    }
    square(&context, along(routeStops, time.truncatingRemainder(dividingBy: 6) / 6), 4, Term.bright.opacity(0.4))
    label(&context, "tor bootstrap", CGPoint(x: 374, y: 700), .trailing)
}

// MARK: the globe

private let globeCentre = CGPoint(x: 195, y: 430)
private let globeRadius: CGFloat = 160
// From this device through guard, middle and the meeting point to the peer.
// この端末から、入口、中間、待ち合わせ点を経て、相手まで。
private let hops: [(point: CGPoint, name: String)] = [
    (CGPoint(x: 62, y: 500), "ME"), (CGPoint(x: 104, y: 390), "G"), (CGPoint(x: 160, y: 330), "M"),
    (CGPoint(x: 195, y: 292), "RP"), (CGPoint(x: 230, y: 330), "M"), (CGPoint(x: 286, y: 390), "G"),
    (CGPoint(x: 328, y: 500), "PEER"),
]

private func drawGlobe(_ context: inout GraphicsContext, _ time: Double) {
    let wire = GraphicsContext.Shading.color(green.opacity(0.13))
    let round = CGRect(
        x: globeCentre.x - globeRadius, y: globeCentre.y - globeRadius, width: globeRadius * 2, height: globeRadius * 2
    )
    context.stroke(Path(ellipseIn: round), with: wire, lineWidth: 1)
    context.stroke(Path(ellipseIn: round.insetBy(dx: -14, dy: -14)), with: wire, style: StrokeStyle(lineWidth: 0.8, dash: [2, 6]))

    // Lines of latitude: flat ellipses. 緯線。平たい楕円。
    for step in -2...2 {
        let y = globeCentre.y + CGFloat(step) * globeRadius * 0.433 * (abs(step) == 2 ? 1 : 1.155)
        let half = (globeRadius * globeRadius - (y - globeCentre.y) * (y - globeCentre.y)).squareRoot()
        context.stroke(Path(ellipseIn: CGRect(x: globeCentre.x - half, y: y - half / 5, width: half * 2, height: half * 2 / 5)), with: wire, lineWidth: 0.8)
    }
    // Lines of longitude: ellipses whose width swings, so the globe seems to turn.
    // 経線。幅が変わる楕円。地球が回って見える。
    for index in 0..<8 {
        let half = globeRadius * CGFloat(abs(cos((time / 16 + Double(index) / 8) * .pi)))
        context.stroke(Path(ellipseIn: CGRect(x: globeCentre.x - half, y: round.minY, width: half * 2, height: round.height)), with: wire, lineWidth: 0.8)
    }

    let points = hops.map(\.point)
    let phase = CGFloat(time.truncatingRemainder(dividingBy: 1)) * -14
    context.stroke(polyline(points), with: .color(green.opacity(0.32)), style: StrokeStyle(lineWidth: 1, dash: [3, 4], dashPhase: phase))
    for (index, hop) in hops.enumerated() {
        square(&context, hop.point, 6, green.opacity(0.08 + 0.24 * pulse(time, 2.4, Double(index) * 0.4)))
        label(&context, hop.name, CGPoint(x: hop.point.x + 6, y: hop.point.y - 10))
    }
    let part = time.truncatingRemainder(dividingBy: 3.1) / 3.1
    square(&context, along(points, part), 5, Term.bright.opacity(0.32))
    square(&context, along(points, 1 - (part + 0.5).truncatingRemainder(dividingBy: 1)), 5, green.opacity(0.32))
    context.opacity = 0.35
    label(&context, "onion v3 · 6hop", CGPoint(x: 16, y: 630))
    label(&context, "1 KiB cells", CGPoint(x: 16, y: 642))
}

// MARK: the radar

private let blips: [(point: CGPoint, name: String)] = [
    (CGPoint(x: 195, y: 430), "ME"), (CGPoint(x: 105, y: 380), ""), (CGPoint(x: 235, y: 310), ""),
    (CGPoint(x: 315, y: 460), "PEER"), (CGPoint(x: 145, y: 530), ""),
]

private func drawRadar(_ context: inout GraphicsContext, _ time: Double) {
    for radius in [50.0, 105.0, 160.0] {
        let ring = CGRect(x: globeCentre.x - radius, y: globeCentre.y - radius, width: radius * 2, height: radius * 2)
        context.stroke(Path(ellipseIn: ring), with: .color(green.opacity(0.13)), lineWidth: 0.7)
    }

    // The sweep: a wedge that goes round once in five seconds. 走査。5 秒で 1 周する扇形。
    let turn = Angle.degrees(time.truncatingRemainder(dividingBy: 5) / 5 * 360)
    var wedge = Path()
    wedge.move(to: globeCentre)
    wedge.addArc(center: globeCentre, radius: globeRadius, startAngle: turn - .degrees(40), endAngle: turn, clockwise: false)
    wedge.closeSubpath()
    context.fill(wedge, with: .color(green.opacity(0.07)))

    for (index, blip) in blips.enumerated() {
        square(&context, blip.point, 6, green.opacity(0.04 + 0.14 * pulse(time, 5, Double(index) * 1.1)))
        if !blip.name.isEmpty {
            label(&context, blip.name, CGPoint(x: blip.point.x + 7, y: blip.point.y + 3))
        }
    }
    context.opacity = 0.35
    label(&context, "ble sweep", CGPoint(x: 16, y: 620))
    label(&context, "1 KiB", CGPoint(x: 16, y: 632))
}

// MARK: the oscilloscope

private let scopeTop: CGFloat = 150
private let scopeBottom: CGFloat = 450

private func wave(_ x: CGFloat, _ shift: CGFloat) -> CGFloat {
    let at = Double(x + shift)

    return CGFloat(sin(at / 9.5) * 16 + sin(at / 23) * 12 + sin(at / 4.1) * 4)
}

private func drawScope(_ context: inout GraphicsContext, _ time: Double) {
    var grid = Path()
    for x in stride(from: CGFloat(0), through: design.width, by: 26) {
        grid.move(to: CGPoint(x: x, y: scopeTop))
        grid.addLine(to: CGPoint(x: x, y: scopeBottom))
    }
    for y in stride(from: scopeTop, through: scopeBottom, by: 25) {
        grid.move(to: CGPoint(x: 0, y: y))
        grid.addLine(to: CGPoint(x: design.width, y: y))
    }
    context.stroke(grid, with: .color(green.opacity(0.08)), lineWidth: 1)

    // The voice as spoken, then as sent. 話した声と、送る声。
    let traces: [(y: CGFloat, speed: Double, color: Color)] = [
        (240, 50, Term.text.opacity(0.18)), (320, 75, green.opacity(0.3)),
    ]
    for trace in traces {
        let points = stride(from: CGFloat(0), through: design.width, by: 4).map {
            CGPoint(x: $0, y: trace.y + wave($0, CGFloat(time * trace.speed)))
        }
        context.stroke(polyline(points), with: .color(trace.color), lineWidth: 1.1)
    }

    for index in 0..<32 {
        let full = 20 + CGFloat((index * 37) % 57)
        let height = full * CGFloat(0.25 + 0.75 * pulse(time, 1.2, Double((index * 13) % 12) / 10))
        let bar = CGRect(x: 8 + CGFloat(index) * 12, y: scopeBottom - height, width: 8, height: height)
        context.fill(Path(bar), with: .color(green.opacity(0.09)))
    }
    context.opacity = 0.35
    label(&context, t("原音"), CGPoint(x: 374, y: 285), .trailing)
    label(&context, t("変換後"), CGPoint(x: 374, y: 365), .trailing)
}

// MARK: the rounds

private let roundCount = 8
private let roundTop: CGFloat = 130
private let roundStep: CGFloat = 66
private let leftX: CGFloat = 110
private let rightX: CGFloat = 280

private func drawRounds(_ context: inout GraphicsContext, _ time: Double) {
    let ink = GraphicsContext.Shading.color(green.opacity(0.14))
    var boxes = Path()
    var links = Path()
    var path = [CGPoint(x: leftX, y: roundTop)]

    for round in 0...roundCount {
        let y = roundTop + CGFloat(round) * roundStep
        boxes.addRect(CGRect(x: leftX - 28, y: y, width: 56, height: 18))
        boxes.addRect(CGRect(x: rightX - 28, y: y, width: 56, height: 18))
        if round == roundCount {
            break
        }

        // The right half goes through F into the left, then the halves swap.
        // 右半分が F を通って左に混ざり、その後、左右が入れ替わる。
        boxes.addRect(CGRect(x: 181, y: y + 28, width: 28, height: 16))
        links.move(to: CGPoint(x: rightX, y: y + 18))
        links.addLine(to: CGPoint(x: 209, y: y + 36))
        links.move(to: CGPoint(x: 181, y: y + 36))
        links.addLine(to: CGPoint(x: leftX + 10, y: y + 36))
        links.move(to: CGPoint(x: leftX, y: y + 44))
        links.addLine(to: CGPoint(x: rightX, y: y + roundStep))
        links.move(to: CGPoint(x: rightX, y: y + 18))
        links.addLine(to: CGPoint(x: leftX, y: y + roundStep))

        let side = round % 2 == 0 ? leftX : rightX
        let other = round % 2 == 0 ? rightX : leftX
        path.append(CGPoint(x: side, y: y + 40))
        path.append(CGPoint(x: other, y: y + roundStep))
    }
    context.stroke(boxes, with: ink, lineWidth: 1)
    context.stroke(links, with: ink, lineWidth: 0.6)

    let packet = along(path, time.truncatingRemainder(dividingBy: 5) / 5)
    context.fill(Path(CGRect(x: packet.x - 4, y: packet.y - 2, width: 8, height: 4)), with: .color(Term.bright.opacity(0.5)))
    context.opacity = 0.35
    label(&context, "round 1 → 8", CGPoint(x: 374, y: 668), .trailing)
}

// MARK: the rain

private let rainColumns = 9
private let rainLines = 90
private let rainPitch: CGFloat = 14
// A column repeats after this many lines, so a shift by them cannot be seen.
// 列はこの行数で繰り返す。その分だけずらしても、見た目は変わらない。
private let rainRepeat = 30

/// Columns of made-up ciphertext drifting up, and a band of light going down.
/// The text never changes; only its place does.
/// 作った暗号文の列が上へ流れ、光の帯が下へ動く。文字は変わらず、位置だけが動く。
private struct Rain: View {
    let still: Bool
    @State private var moved = false

    var body: some View {
        GeometryReader { area in
            let scale = area.size.width / design.width

            ZStack(alignment: .topLeading) {
                ForEach(0..<rainColumns, id: \.self) { column in
                    Text(Self.texts[column])
                        .font(.custom(Term.fontName, fixedSize: 9 * scale)).foregroundColor(green.opacity(0.055))
                        .lineSpacing(0).fixedSize()
                        .frame(height: rainPitch * scale * CGFloat(rainLines), alignment: .top)
                        .offset(x: (14 + CGFloat(column) * 42) * scale, y: moved ? -rainPitch * scale * CGFloat(rainRepeat) : 0)
                        .animation(drift(18 + Double(column) * 3), value: moved)
                }
                LinearGradient(colors: [green.opacity(0), green.opacity(0.08)], startPoint: .top, endPoint: .bottom)
                    .frame(height: 40)
                    .offset(y: moved ? area.size.height : -40)
                    .animation(drift(6), value: moved)
            }
            .frame(width: area.size.width, height: area.size.height, alignment: .topLeading)
            .clipped()
        }
        .allowsHitTesting(false)
        .onAppear { moved = !still }
    }

    private func drift(_ seconds: Double) -> Animation? {
        still ? nil : .linear(duration: seconds).repeatForever(autoreverses: false)
    }

    // Made once: eight hex digits a line, the same after every `rainRepeat` lines.
    // 1 回だけ作る。1 行に 16 進 8 桁。`rainRepeat` 行ごとに同じ内容。
    private static let texts: [String] = (0..<rainColumns).map { column in
        var seed = UInt32(truncatingIfNeeded: 0x9E37_79B9 &* UInt32(column + 1))
        let block: [String] = (0..<rainRepeat).map { _ in
            seed = seed &* 1_664_525 &+ 1_013_904_223

            return String(format: "%08x", seed)
        }

        return (0..<rainLines).map { block[$0 % rainRepeat] }.joined(separator: "\n")
    }
}
