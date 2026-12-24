import 'package:cipher_desk/session/video_colours.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('the layout matches the Rust side', () {
    // As in rust/core/src/planes.rs: a whole 1080p screen, then an odd part.
    expect(VideoPlanes(0, 0, 1920, 1080).bytes, 1920 * 1080 * 3 ~/ 2);
    final odd = VideoPlanes(3, 5, 6, 4);
    expect((odd.left, odd.top, odd.stride, odd.rows, odd.allRows), (2, 4, 8, 5, 8));
  });

  test('the processor formula: grey, and clamped colours', () {
    final part = VideoPlanes(0, 0, 4, 2);
    final bytes = VideoColours.noise(part.bytes, 1);
    // Rows of brightness 100, colours in the middle: plain grey.
    bytes.fillRange(0, 8, 100);
    bytes.fillRange(8, 12, 128);
    expect(VideoColours.rightColours(part, bytes).take(4), [100, 100, 100, 255]);
    // Far red (V at its largest): red is capped, green goes down.
    bytes.fillRange(10, 12, 255);
    expect(VideoColours.rightColours(part, bytes).take(4), [255, 40, 100, 255]);
  });

  testWidgets('the graphics chip program gives the same colours', (tester) async {
    await tester.runAsync(() async {
      final colours = await VideoColours.load();
      expect(colours, isNotNull, reason: VideoColours.note);
      for (final part in [
        VideoPlanes(0, 0, 64, 48),
        VideoPlanes(1, 0, 63, 47),
        VideoPlanes(0, 1, 5, 3),
        VideoPlanes(7, 9, 1, 1),
        VideoPlanes(10, 20, 301, 200),
      ]) {
        final off = await colours!.largestError(part, VideoColours.noise(part.bytes, part.width));
        expect(off, lessThanOrEqualTo(1), reason: '${part.width} x ${part.height}');
      }
    });
  });
}
