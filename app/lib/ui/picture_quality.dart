import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../src/rust/api/session.dart' show PictureQuality;

/// Whether this kind of device can show the Smooth level's video. (Whether its
/// graphics chip really can is checked when connecting.)
bool get smoothWorksHere =>
    defaultTargetPlatform == TargetPlatform.windows ||
    defaultTargetPlatform == TargetPlatform.android;

const _smoothHere = 'Best for everyday use with Share screen. Sharp text, smooth video and '
    'scrolling. Uses the graphics chip.';
const _smoothElsewhere = 'Not available on this device yet: works like Best quality here.';

/// The order the levels are listed in. (In the code and in saved connections
/// Smooth is called `video`.)
List<PictureQuality> get pictureQualityOrder => [
      if (smoothWorksHere) PictureQuality.video,
      PictureQuality.best,
      if (!smoothWorksHere) PictureQuality.video,
      PictureQuality.balanced,
      PictureQuality.speed,
    ];

/// What a new Share screen connection starts with. (Smooth falls back to
/// Best quality by itself where either side can't do it.)
PictureQuality get shareScreenQuality =>
    smoothWorksHere ? PictureQuality.video : PictureQuality.best;

/// Names and help for the picture quality setting.
extension PictureQualityText on PictureQuality {
  String get label => switch (this) {
        PictureQuality.best => 'Best quality',
        PictureQuality.balanced => 'Balanced',
        PictureQuality.speed => 'Speed',
        PictureQuality.video => 'Smooth',
      };

  String get description => switch (this) {
        PictureQuality.best => 'Exact picture at all times. Video and scrolling can be jerky.',
        PictureQuality.balanced => 'Slightly softer picture that uses less data.',
        PictureQuality.speed => 'For very slow connections. Lowest picture quality.',
        PictureQuality.video => smoothWorksHere ? _smoothHere : _smoothElsewhere,
      };

  IconData get icon => switch (this) {
        PictureQuality.best => Icons.high_quality_outlined,
        PictureQuality.balanced => Icons.tune,
        PictureQuality.speed => Icons.speed,
        PictureQuality.video => Icons.videocam_outlined,
      };
}
