// Video pictures arrive in the video's own colours (YUV 4:2:0). Turning them
// into screen colours is quick work for a graphics chip and slow work for an
// older processor, so shaders/video.frag does it while the picture is drawn.
//
// Not every graphics chip or driver can be trusted with it, so a small test
// picture is converted first and compared with the right answer. Only when
// that matches does the session ask for unconverted pictures; otherwise the
// processor converts them in Rust, as before.
//
// Some newer graphics chips keep every finished picture slightly compressed
// (Flutter asks for it), whoever made its colours. A noisy test picture then
// never comes back exactly. There the shader's picture is compared with the
// processor's one after both went the same way.

import 'dart:async';
import 'dart:typed_data';
import 'dart:ui' as ui;

/// How far apart two pictures are: the largest difference of a colour value
/// (0 to 255) and the average one.
class ColourDifference {
  const ColourDifference(this.largest, this.average);

  /// Between two pictures of the same size, colour value by colour value.
  factory ColourDifference.between(Uint8List a, Uint8List b) {
    if (a.isEmpty || a.length != b.length) return const ColourDifference(255, 255);
    var largest = 0;
    var sum = 0;
    for (var i = 0; i < a.length; i++) {
      final off = (a[i] - b[i]).abs();
      if (off > largest) largest = off;
      sum += off;
    }
    return ColourDifference(largest, sum / a.length);
  }

  final int largest;
  final double average;

  @override
  String toString() => 'largest $largest, average ${average.toStringAsFixed(2)}';
}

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
      final bytes = _testBytes();
      final right = rightColours(_testPart, bytes);
      final shader = await colours._shaderPicture(_testPart, bytes);
      final exact = ColourDifference.between(shader, right);
      if (exact.largest <= 1) {
        note = 'graphics chip (check passed, largest difference ${exact.largest})';
        return colours;
      }
      final plain = await plainPicture(_testPart, right);
      final storing = ColourDifference.between(plain, right);
      final shaders = ColourDifference.between(shader, plain);
      final numbers = 'shader against processor: $shaders; '
          'keeping a picture: $storing; both: $exact';
      if (goodEnough(storing: storing, shader: shaders)) {
        note = 'graphics chip (check passed; this device keeps pictures slightly compressed; '
            '$numbers)';
        return colours;
      }
      note = 'processor (the graphics chip check was off; $numbers)';
    } catch (e) {
      note = 'processor (the graphics chip check failed: ${e.runtimeType})';
    }
    return null;
  }

  /// Whether the shader can be trusted although its test picture did not come
  /// back exactly. [storing]: what this device changes in a picture with the
  /// processor's colours; [shader]: the shader's picture against that one.
  /// The device itself must be the one that changes pictures, and the shader
  /// must add next to nothing: one wrong row or column would already show in
  /// the largest difference, slightly wrong colours in the average.
  static bool goodEnough({required ColourDifference storing, required ColourDifference shader}) =>
      storing.largest > 1 && shader.largest <= storing.largest && shader.average <= 0.5;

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
  Future<int> largestError(VideoPlanes part, Uint8List bytes) async => ColourDifference.between(
        await _shaderPicture(part, bytes),
        rightColours(part, bytes),
      ).largest;

  /// [part] in the shader's colours, drawn and read back (RGBA).
  Future<Uint8List> _shaderPicture(VideoPlanes part, Uint8List bytes) async {
    final planes = await upload(part, bytes);
    final drawn = await _drawn(part, (canvas) => draw(canvas, part, planes));
    planes.dispose();
    return drawn;
  }

  /// [part] in finished colours ([rgba]), drawn and read back the same way as
  /// a session shows pictures the processor made.
  static Future<Uint8List> plainPicture(VideoPlanes part, Uint8List rgba) async {
    final done = Completer<ui.Image>();
    ui.decodeImageFromPixels(
        rgba, part.width, part.height, ui.PixelFormat.rgba8888, done.complete);
    final image = await done.future;
    final drawn = await _drawn(
      part,
      (canvas) => canvas.drawImage(
        image,
        ui.Offset(part.x.toDouble(), part.y.toDouble()),
        ui.Paint()
          ..blendMode = ui.BlendMode.src
          ..filterQuality = ui.FilterQuality.none,
      ),
    );
    image.dispose();
    return drawn;
  }

  /// What [paint] draws at the place of [part], read back (RGBA). Empty when
  /// the device doesn't give it back.
  static Future<Uint8List> _drawn(VideoPlanes part, void Function(ui.Canvas) paint) async {
    final recorder = ui.PictureRecorder();
    paint(ui.Canvas(recorder));
    final picture = recorder.endRecording();
    final width = part.x + part.width;
    final image = picture.toImageSync(width, part.y + part.height);
    picture.dispose();
    final data = await image.toByteData(format: ui.ImageByteFormat.rawRgba);
    image.dispose();
    if (data == null) return Uint8List(0);
    final out = Uint8List(part.width * part.height * 4);
    for (var y = 0; y < part.height; y++) {
      final from = ((part.y + y) * width + part.x) * 4;
      out.setRange(y * part.width * 4, (y + 1) * part.width * 4,
          data.buffer.asUint8List(data.offsetInBytes + from, part.width * 4));
    }
    return out;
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
