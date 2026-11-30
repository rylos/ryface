# Embedded models

All models are compiled into `ryfaced` (and the CLI's offline tools) and checked against
the SHA-256 below at build time (`crates/ryface-models/build.rs`).

| File | Role | License | Source | SHA-256 |
|---|---|---|---|---|
| `face_detection_yunet_2023mar.onnx` | face detection + 5 landmarks | MIT ([LICENSE.yunet](LICENSE.yunet)) | [OpenCV Zoo](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet) | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` |
| `face_recognition_sface_2021dec.onnx` | face embedding (128-d) | Apache-2.0 ([LICENSE.sface](LICENSE.sface)) | [OpenCV Zoo](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface) | `0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79` |

Excluded on purpose: InsightFace models (SCRFD, buffalo_l, antelopev2) and anything trained
on iBUG 300-W, because their licenses forbid commercial use.
