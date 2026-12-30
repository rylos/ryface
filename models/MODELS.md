# Embedded models

All models are compiled into `ryfaced` (and the CLI's offline tools) and checked against
the SHA-256 below at build time (`crates/ryface-models/build.rs`).

| File | Role | License | Source | SHA-256 |
|---|---|---|---|---|
| `face_detection_yunet_2023mar.onnx` | face detection + 5 landmarks | MIT ([LICENSE.yunet](LICENSE.yunet)) | [OpenCV Zoo](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet) | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` |
| `face_recognition_sface_2021dec.onnx` | face embedding (128-d) | Apache-2.0 ([LICENSE.sface](LICENSE.sface)) | [OpenCV Zoo](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface) | `0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79` |
| `iris_landmark.tflite` | eye contour (71) landmarks (eyelid openness; iris head pruned) | Apache-2.0 ([LICENSE.iris](LICENSE.iris)) | [MediaPipe](https://storage.googleapis.com/mediapipe-assets/iris_landmark.tflite) | `d1744d2a09c25f501d39eba4faff47e53ecca8852c5ce19bce8eeac39357521f` |
| `gaze_estimation_adas_0002.onnx` | 3-D gaze direction vector | Apache-2.0 ([LICENSE.gaze](LICENSE.gaze)) | [OpenVINO Open Model Zoo](https://github.com/openvinotoolkit/open_model_zoo/tree/master/models/intel/gaze-estimation-adas-0002) | `e6bde9fde3db47e8bab4a32e32e94932e6d1dcf8861ff6854dbe50456b72a4b6` |

`gaze_estimation_adas_0002.onnx` is an ONNX export of Intel's OpenVINO FP32 model; its
conv and fully-connected weight tensors match Intel's official OpenVINO 2021.4
`FP32/gaze-estimation-adas-0002.bin` (`ac0f628715e705a38ceaddf1c81ae53e77130f599bb5dcb9f4cb6decb384b2ec`).

Excluded on purpose: InsightFace models (SCRFD, buffalo_l, antelopev2) and anything trained
on iBUG 300-W or Gaze360, because their licenses forbid commercial use.
