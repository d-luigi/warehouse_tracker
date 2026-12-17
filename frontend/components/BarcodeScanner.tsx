"use client";

import { FormEvent, useEffect, useRef, useState } from "react";
import { BrowserMultiFormatReader } from "@zxing/browser";
import { DecodeHintType } from "@zxing/library";
import Modal from "./Modal";

function cameraMessage(error: unknown): string {
  const name = error instanceof DOMException ? error.name : "";
  if (name === "NotAllowedError" || name === "SecurityError") {
    return "Camera access was blocked. Allow it in your browser settings, or enter the barcode below.";
  }
  if (name === "NotFoundError" || name === "DevicesNotFoundError") {
    return "No camera was found. Enter the barcode below instead.";
  }
  if (name === "NotReadableError" || name === "TrackStartError") {
    return "The camera is busy in another app. Close that app or enter the barcode below.";
  }
  return "Couldn’t start the camera. Enter the barcode below instead.";
}

export default function BarcodeScanner({
  onClose,
  onScan,
}: {
  onClose: () => void;
  onScan: (code: string) => void;
}) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const decodedRef = useRef(false);
  const [cameraError, setCameraError] = useState<string | null>(null);
  const [cameraReady, setCameraReady] = useState(false);
  const [code, setCode] = useState("");

  useEffect(() => {
    const reader = new BrowserMultiFormatReader(
      new Map([[DecodeHintType.TRY_HARDER, true]]),
    );
    let active = true;
    let stream: MediaStream | null = null;
    let video: HTMLVideoElement | null = null;
    let stopDecoder: (() => void) | null = null;
    let invertedScanTimer: number | null = null;
    const invertedCanvas = document.createElement("canvas");
    const invertedContext = invertedCanvas.getContext("2d", { willReadFrequently: true });

    function stopScanning() {
      stopDecoder?.();
      if (invertedScanTimer !== null) window.clearInterval(invertedScanTimer);
      stream?.getTracks().forEach((track) => track.stop());
      if (video) {
        video.pause();
        video.srcObject = null;
      }
    }

    function scanInvertedFrame() {
      const video = videoRef.current;
      if (!active || decodedRef.current || !video || !invertedContext || video.videoWidth === 0) return;
      const scale = Math.min(1, 1280 / video.videoWidth);
      const width = Math.round(video.videoWidth * scale);
      const height = Math.round(video.videoHeight * scale);
      if (invertedCanvas.width !== width || invertedCanvas.height !== height) {
        invertedCanvas.width = width;
        invertedCanvas.height = height;
      }
      try {
        invertedContext.drawImage(video, 0, 0, width, height);
        const pixels = invertedContext.getImageData(0, 0, width, height);
        for (let i = 0; i < pixels.data.length; i += 4) {
          pixels.data[i] = 255 - pixels.data[i];
          pixels.data[i + 1] = 255 - pixels.data[i + 1];
          pixels.data[i + 2] = 255 - pixels.data[i + 2];
        }
        invertedContext.putImageData(pixels, 0, 0);
        const result = reader.decodeFromCanvas(invertedCanvas);
        if (result && !decodedRef.current) {
          decodedRef.current = true;
          stopScanning();
          onScan(result.getText().trim());
        }
      } catch {
        // A frame without a readable barcode is expected while the camera is moving.
      }
    }

    async function startCamera() {
      if (!window.isSecureContext) {
        setCameraError("Camera access requires HTTPS or localhost. Open the app on a secure address, or enter the barcode below.");
        return;
      }
      if (!navigator.mediaDevices?.getUserMedia || !videoRef.current) {
        setCameraError("Camera scanning isn’t available here. Enter the barcode below instead.");
        return;
      }
      let videoStarted = false;
      try {
        stream = await navigator.mediaDevices.getUserMedia({
          audio: false,
          video: {
            facingMode: { ideal: "environment" },
            width: { ideal: 1280 },
          },
        });
        video = videoRef.current;
        if (!active || !video) {
          stream.getTracks().forEach((track) => track.stop());
          return;
        }
        video.srcObject = stream;
        await video.play();
        if (!active) return;
        videoStarted = true;
        setCameraReady(true);
        invertedScanTimer = window.setInterval(scanInvertedFrame, 450);

        const controls = await reader.decodeFromVideoElement(video, (result, error) => {
            if (!active || decodedRef.current) return;
            if (!result) {
              if (error && !["NotFoundException", "ChecksumException", "FormatException"].includes(error.name)) {
                setCameraError("Camera is on, but the scanner couldn’t read this frame. Move the barcode closer and reduce glare.");
              }
              return;
            }
            if (error) {
              setCameraError("Camera is on, but the scanner couldn’t read this frame. Move the barcode closer and reduce glare.");
              return;
            }
            decodedRef.current = true;
            stopScanning();
            onScan(result.getText().trim());
          });
        stopDecoder = () => controls.stop();
        if (!active) controls.stop();
      } catch (error) {
        if (active && videoStarted) {
          setCameraError("Camera feed is on, but barcode scanning couldn’t start. Enter the barcode below.");
        } else if (active) {
          stream?.getTracks().forEach((track) => track.stop());
          if (video) video.srcObject = null;
          setCameraError(cameraMessage(error));
        }
      }
    }

    void startCamera();
    return () => {
      active = false;
      stopScanning();
    };
  }, [onScan]);

  function submitManual(e: FormEvent) {
    e.preventDefault();
    const value = code.trim();
    if (value) onScan(value);
  }

  return (
    <Modal title="Scan product barcode" onClose={onClose}>
      <div className="scanner-content">
        <div className="scanner-view" aria-label="Live barcode camera preview">
          <video ref={videoRef} className="scanner-video" autoPlay muted playsInline />
          {!cameraReady && (
            <div className="scanner-placeholder" role="status">
              {cameraError ? "Camera unavailable" : "Starting camera…"}
            </div>
          )}
          {cameraReady && <div className="scanner-guide" aria-hidden="true"><span /></div>}
        </div>
        <p className="scanner-instructions" role="status">
          Hold the barcode in the frame. Sideways, upside-down, and light-on-dark codes are checked too.
        </p>
        {cameraError && <p className="scanner-hint">{cameraError}</p>}

        <form className="form scanner-manual" onSubmit={submitManual}>
          <label className="field">
            <span>Or enter the barcode</span>
            <input
              autoComplete="off"
              autoCapitalize="off"
              value={code}
              onChange={(e) => setCode(e.target.value)}
              placeholder="Barcode or product code"
              aria-label="Enter barcode manually"
            />
          </label>
          <div className="form-actions">
            <button type="button" className="btn btn-quiet" onClick={onClose}>Cancel</button>
            <button type="submit" className="btn btn-primary" disabled={!code.trim()}>
              Use barcode
            </button>
          </div>
        </form>
        <p className="scanner-footnote">
          Product names are suggested when the barcode is in the public catalog. You can add unlisted items manually.
        </p>
      </div>
    </Modal>
  );
}
