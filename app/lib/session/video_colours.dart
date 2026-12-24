// Video pictures arrive in the video's own colours (YUV 4:2:0). Turning them
// into screen colours is quick work for a graphics chip and slow work for an
// older processor, so shaders/video.frag does it while the picture is drawn.
//
// Not every graphics chip or driver can be trusted with it, so a small test
// picture is converted first and compared with the right answer. Only when
// that matches does the session ask for unconverted pictures; otherwise the
// processor converts them in Rust, as before.

import 'dart:async';
import 'dart:typed_data';
import 'dart:ui' as ui;

/// Where a part of a video picture is in its block of bytes
/// (the layout is described in rust/core/src/planes.rs).
class VideoPlanes {
  VideoPlanes(this.x, this.y, this.width, this.height);

  /// The part of the screen, in pixels.
  final int x;
  final int y;
  final int width;
  final int height;

  /// The bytes start at even coordinates: 2 x 2 pixels share their colours.
  int get left => x - x % 2;
  int get top => y - y % 2;
  int get stride => (x + width - left + 3) ~/ 4 * 4;
  int get rows => y + height - top;
  int get allRows => rows + (rows + 1) ~/ 2;
  int get bytes => stride * allRows;
}

class VideoColours {
  VideoColours._(this._program);

  final ui.FragmentProgram _program;

  static Future<VideoColours?>? _loaded;

  /// Why the graphics chip is or isn't used, for the Report Problem log.
  static String note = 'not needed so far';

  /// Ready to use, or null when this device's graphics chip can't do it.
  /// Checked once while the app runs.
  static Future<VideoColours?> load() => _loaded ??= _load().timeout(
        const Duration(seconds: 3),
        onTimeout: () {
          note = 'processor (the graphics chip check took too long)';
          return null;
        },
      );

  static Future<VideoColours?> _load() async {
    try {
      final colours = VideoColours._(await ui.FragmentProgram.fromAsset('shaders/video.frag'));
      final off = await colours.largestError(_testPart, _testBytes());
      if (off <= 1) {
        note = 'graphics chip (check passed, largest difference $off)';
        return colours;
      }
      note = 'processor (the graphics chip check was off by $off)';
    } catch (e) {
      note = 'processor (the graphics chip check failed: ${e.runtimeType})';
    }
    return null;
  }

  /// Puts the bytes of [part] on the graphics chip.
  static Future<ui.Image> upload(VideoPlanes part, Uint8List bytes) {
    final done = Completer<ui.Image>();
    ui.decodeImageFromPixels(
        bytes, part.stride ~/ 4, part.allRows, ui.PixelFormat.rgba8888, done.complete);
    return done.future;
  }

  /// Draws [part] in screen colours at its place on [canvas] (which must not
  /// be scaled or moved). [planes] comes from [upload].
  void draw(ui.Canvas canvas, VideoPlanes part, ui.Image planes) {
    final shader = _program.fragmentShader()
      ..setFloat(0, part.left.toDouble())
      ..setFloat(1, part.top.toDouble())
      ..setFloat(2, part.stride.toDouble())
      ..setFloat(3, part.rows.toDouble())
      ..setFloat(4, planes.width.toDouble())
      ..setFloat(5, planes.height.toDouble())
      ..setImageSampler(0, planes);
    canvas.drawRect(
      ui.Rect.fromLTWH(
          part.x.toDouble(), part.y.toDouble(), part.width.toDouble(), part.height.toDouble()),
      ui.Paint()
        ..blendMode = ui.BlendMode.src
        ..isAntiAlias = false
        ..shader = shader,
    );
    shader.dispose();
  }

  /// The largest difference (0 to 255) between the graphics chip's colours
  /// for [part] and the right ones.
  Future<int> largestError(VideoPlanes part, Uint8List bytes) async {
    final planes = await upload(part, bytes);
    final recorder = ui.PictureRecorder();
    draw(ui.Canvas(recorder), part, planes);
    final picture = recorder.endRecording();
    final width = part.x + part.width;
    final image = picture.toImageSync(width, part.y + part.height);
    picture.dispose();
    planes.dispose();
    final data = await image.toByteData(format: ui.ImageByteFormat.rawRgba);
    image.dispose();
    if (data == null) return 255;
    final right = rightColours(part, bytes);
    var largest = 0;
    for (var y = 0; y < part.height; y++) {
      for (var i = 0; i < part.width * 4; i++) {
        final got = data.getUint8(((part.y + y) * width + part.x) * 4 + i);
        final off = (got - right[y * part.width * 4 + i]).abs();
        if (off > largest) largest = off;
      }
    }
    return largest;
  }

  /// The screen colours (RGBA) of [part], worked out on the processor.
  static Uint8List rightColours(VideoPlanes part, Uint8List bytes) {
    final out = Uint8List(part.width * part.height * 4);
    var o = 0;
    for (var y = part.y - part.top; y < part.rows; y++) {
      for (var x = part.x - part.left; x < part.x - part.left + part.width; x++) {
        final luma = 256 * bytes[y * part.stride + x];
        final pair = (part.rows + y ~/ 2) * part.stride + x ~/ 2;
        final u = bytes[pair] - 128;
        final v = bytes[pair + part.stride ~/ 2] - 128;
        out[o++] = ((luma + 403 * v) >> 8).clamp(0, 255);
        out[o++] = ((luma - 48 * u - 120 * v) >> 8).clamp(0, 255);
        out[o++] = ((luma + 475 * u) >> 8).clamp(0, 255);
        out[o++] = 255;
      }
    }
    return out;
  }

  /// The test picture: noise, so every byte value and place is used, at an
  /// odd position with odd sizes.
  static final VideoPlanes _testPart = VideoPlanes(3, 5, 197, 131);

  static Uint8List _testBytes() => noise(_testPart.bytes, 20261224);

  /// [length] bytes that look random but are always the same for a [seed].
  static Uint8List noise(int length, int seed) {
    final out = Uint8List(length);
    var x = seed;
    for (var i = 0; i < length; i++) {
      x = (x * 1103515245 + 12345) & 0x7fffffff;
      out[i] = x >> 16;
    }
    return out;
  }
}
