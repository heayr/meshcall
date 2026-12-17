package org.meshcall;

import android.Manifest;
import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.ImageFormat;
import android.graphics.Insets;
import android.graphics.Matrix;
import android.graphics.Rect;
import android.graphics.SurfaceTexture;
import android.graphics.YuvImage;
import android.hardware.Camera;
import android.os.Bundle;
import android.os.Handler;
import android.os.SystemClock;
import android.text.InputType;
import android.util.Log;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.FrameLayout;
import java.io.ByteArrayOutputStream;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * NativeActivity с невидимым фокусируемым MeshEdit + статический JNI-мост IME.
 *
 * Проблема: NativeContentView — non-focusable View, IME никогда не получает
 * InputConnection, текст с клавиатуры не доходит до winit.
 *
 * Решение (см. docs/design/DECISIONS.md):
 *  1. НЕ setContentView(MeshEdit) — это заменило бы содержимое окна. После
 *     super.onCreate() добавляем на DecorView невидимый 1x1 MeshEdit
 *     (focusable + focusableInTouchMode, alpha 0): IME получает InputConnection,
 *     вёрстка iced не тронута.
 *  2. MeshInputConnection форвардит только commitText / deleteSurroundingText /
 *     sendKeyEvent(DEL, ENTER) / performEditorAction в Rust-статические natives.
 *     setComposingText НЕ переопределён — BaseInputConnection ведёт preedit
 *     (принятое ограничение: preedit в приложение не доходит).
 *  3. showKeyboard()/hideKeyboard() — статические методы; вызываются из winit
 *     set_ime_allowed через run_on_java_main_thread (native-потоки не могут
 *     FindClass классы приложения). SHOW_IMPLICIT + retry через +150мс,
 *     т.к. IMM.dispatchCheckFocus асинхронный.
 *  4. nativeInit() — только проверка готовности JVM и наличия символов;
 *     Java ловит UnsatisfiedLinkError (не фатально). libmeshcall.so грузится
 *     NativeActivity'ом в super.onCreate() — System.loadLibrary не нужен.
 *  5. TESTIME приходит через onNewIntent (launchMode="singleTop"): пересоздать
 *     InputConnection, commitText + performEditorAction(DONE).
 */
public class MeshActivity extends NativeActivity {
    private static final String TAG = "meshcall";

    /** Статическая ссылка на activity — для JNI show/hide keyboard. */
    private static volatile MeshActivity sActivity;
    /** Статическая ссылка на редактор: из него создаётся InputConnection. */
    private static volatile MeshEdit sEditor;

    @Override
    public void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        sActivity = this;
        // Регистрируем libmeshcall.so в classloader, чтобы JNI мог найти Java_org_meshcall_* символы.
        // NativeActivity загружает либу через dlopen, но не регистрирует в classloader,
        // поэтому ART не находит native-методы без явного System.loadLibrary.
        try {
            System.loadLibrary("meshcall");
        } catch (UnsatisfiedLinkError e) {
            Log.w(TAG, "System.loadLibrary(meshcall) failed, symbols may not resolve", e);
        }
        // stateHidden: клавиатура скрыта при первом открытии Activity, но НЕ задаёт
        // постоянного предпочтения скрытого состояния. stateAlwaysHidden конфликтует
        // с showSoftInput и подавлял открытие по тапу. Открытие — только явным
        // showSoftInput(edit, 0) из showKeyboard().
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN
            | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);

        // Невидимый 1x1 MeshEdit поверх DecorView: focusable, даёт IME InputConnection.
        // Тачи не перехватывает (View не кликабелен), вёрстку не занимает.
        MeshEdit edit = new MeshEdit(this);
        edit.setFocusable(true);
        edit.setFocusableInTouchMode(true);
        edit.setAlpha(0f);
        ((FrameLayout) getWindow().getDecorView())
            .addView(edit, new FrameLayout.LayoutParams(1, 1, Gravity.TOP | Gravity.START));
        sEditor = edit;
        edit.requestFocus();

        // Повторный запрос фокуса: на момент onCreate decor может быть не готов.
        new Handler(getMainLooper()).postDelayed(new Runnable() {
            @Override
            public void run() {
                if (sEditor != null) {
                    sEditor.requestFocus();
                }
            }
        }, 150);

        // nativeInit НЕ вызываем здесь: NativeActivity грузит libmeshcall.so
        // асинхронно (native-поток стартует после onCreate) — гонка. Мост
        // вызывается только на пользовательский ввод, когда либа уже загружена.

        installWindowInsetsBridge();
    }

    /**
     * Edge-to-edge (targetSdk 35): NativeActivity рисует под статус-баром и
     * вырезом — window-оптический opt-out геометрию окна НЕ меняет (проверено).
     * adjustResize окно НЕ ресайзит под IME (тоже проверено): клавиатура
     * оверлеит композер — форвардим и Type.ime, Rust поднимает композер
     * отступом = высоте клавиатуры.
     *
     * Слушаем реальные window insets на DecorView (systemBars | displayCutout
     * + ime) и форвардим их (физ. px) плюс плотность экрана в Rust через JNI.
     * Инсеты не консюмя: winit/жесты работают как есть.
     */
    private void installWindowInsetsBridge() {
        final View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((v, insets) -> {
            final Insets bars = insets.getInsets(
                    WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            final Insets ime = insets.getInsets(WindowInsets.Type.ime());
            nativeSetInsets(bars.left, bars.top, bars.right, bars.bottom, ime.bottom);
            nativeSetDensity(getResources().getDisplayMetrics().density);
            // Не консюмя — дальше по иерархии (NativeContentView, жесты).
            return insets;
        });
        decor.requestApplyInsets();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (intent == null || !"org.meshcall.TESTIME".equals(intent.getAction())) {
            return;
        }
        final String text = intent.getStringExtra("text");
        final boolean enter = intent.getBooleanExtra("enter", false);
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                MeshEdit edit = sEditor;
                if (edit == null) {
                    return;
                }
                // Пересоздаём InputConnection — старый мог устареть после re-focus.
                InputConnection ic = edit.onCreateInputConnection(new EditorInfo());
                if (text != null && !text.isEmpty()) {
                    ic.commitText(text, 1);
                }
                if (enter) {
                    ic.performEditorAction(EditorInfo.IME_ACTION_DONE);
                }
            }
        });
    }

    /** Отложенный показ: клавиатура должна открыться; ждём фокуса окна. */
    private static volatile boolean sPendingShow = false;

    /** Показать софт-клавиатуру. Вызывается из winit set_ime_allowed(true) через JNI. */
    @SuppressWarnings("unused")
    public static void showKeyboard() {
        final MeshActivity a = sActivity;
        if (a == null) {
            return;
        }
        a.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                doShowKeyboard(a);
            }
        });
    }

    /**
     * Явный показ по тапу пользователя. НЕ SHOW_IMPLICIT (IME может проигнорировать)
     * и НЕ SHOW_FORCED (устарел). requestFocus → дождаться фокуса окна →
     * restartInput (пересоздать InputConnection) → showSoftInput(edit, 0).
     * Flag 0 = явный запрос, IME обязан его обработать.
     */
    private static void doShowKeyboard(MeshActivity a) {
        MeshEdit edit = sEditor;
        if (edit == null) {
            return;
        }
        sPendingShow = true;
        edit.requestFocus();
        edit.post(new Runnable() {
            @Override
            public void run() {
                showSoftInputWhenFocused(a);
            }
        });
    }

    /** Спрятать софт-клавиатуру. Вызывается из winit set_ime_allowed(false) через JNI. */
    @SuppressWarnings("unused")
    public static void hideKeyboard() {
        final MeshActivity a = sActivity;
        if (a == null) {
            return;
        }
        a.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                sPendingShow = false;
                MeshEdit edit = sEditor;
                if (edit == null) {
                    return;
                }
                InputMethodManager imm =
                    (InputMethodManager) a.getSystemService(Context.INPUT_METHOD_SERVICE);
                if (imm != null) {
                    imm.hideSoftInputFromWindow(edit.getWindowToken(), 0);
                }
                edit.clearFocus();
            }
        });
    }

    /**
     * Когда окно получает фокус и был отложенный показ — докручиваем открытие:
     * IMM.dispatchCheckFocus асинхронный, showSoftInput до фокуса молча мимо.
     */
    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (!hasFocus) {
            return;
        }
        final MeshActivity a = this;
        MeshEdit edit = sEditor;
        if (edit == null) {
            return;
        }
        edit.post(new Runnable() {
            @Override
            public void run() {
                showSoftInputWhenFocused(a);
            }
        });
    }

    /** Показ клавиатуры, только если есть отложенный запрос и фокус окна. */
    private static void showSoftInputWhenFocused(MeshActivity a) {
        if (!sPendingShow) {
            return;
        }
        MeshEdit edit = sEditor;
        if (edit == null || !edit.hasWindowFocus()) {
            return;
        }
        InputMethodManager imm =
            (InputMethodManager) a.getSystemService(Context.INPUT_METHOD_SERVICE);
        if (imm == null) {
            return;
        }
        imm.restartInput(edit);
        imm.showSoftInput(edit, 0);
    }

    /**
     * Невидимый фокусируемый текстовый редактор: даёт IME InputConnection.
     * onCheckIsTextEditor=true — IMM считает его текстовым вводом.
     */
    public static class MeshEdit extends View {
        public MeshEdit(Context context) {
            super(context);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo outAttrs) {
            outAttrs.inputType = InputType.TYPE_CLASS_TEXT;
            outAttrs.imeOptions =
                EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            return new MeshInputConnection(this);
        }
    }

    /**
     * InputConnection, форвардящий ввод в Rust (экспорты apps/voice/src/ime_bridge.rs).
     * setComposingText НЕ переопределён — BaseInputConnection сам ведёт preedit.
     */
    static class MeshInputConnection extends BaseInputConnection {
        MeshInputConnection(View targetView) {
            super(targetView, true);
        }

        @Override
        public boolean commitText(CharSequence text, int newCursorPos) {
            if (text != null && text.length() > 0) {
                nativeCommitText(text.toString());
            }
            return true;
        }

        @Override
        public boolean deleteSurroundingText(int beforeLength, int afterLength) {
            nativeDeleteSurrounding(beforeLength, afterLength);
            return true;
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int beforeLength, int afterLength) {
            // Приближение: трактуем как UTF-16 единицы (Gboard редко зовёт этот метод).
            return deleteSurroundingText(beforeLength, afterLength);
        }

        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            if (event.getAction() == KeyEvent.ACTION_DOWN) {
                if (event.getKeyCode() == KeyEvent.KEYCODE_DEL) {
                    nativeDeleteSurrounding(1, 0);
                    return true;
                }
                if (event.getKeyCode() == KeyEvent.KEYCODE_ENTER) {
                    nativeEditorAction(EditorInfo.IME_ACTION_DONE);
                    return true;
                }
            }
            return super.sendKeyEvent(event);
        }

        @Override
        public boolean performEditorAction(int editorAction) {
            nativeEditorAction(editorAction);
            return true;
        }

        @Override
        public CharSequence getTextBeforeCursor(int n, int flags) {
            // Внутренний буфер BaseInputConnection разошёлся с app.input —
            // пустая строка, чтобы IME не показывал подсказки из устаревшего текста.
            return "";
        }

        @Override
        public CharSequence getTextAfterCursor(int n, int flags) {
            return "";
        }
    }

    // ─────────────── видеозвонки: Camera API → JPEG → nativeVideoFrame ───────────────
    // Камера живёт только во время видеозвонка (startVideo/stopVideo из Rust).
    // Превью-кадры NV21 конвертируются в JPEG 240x320 (поворот под портрет) на
    // фоновом потоке с троттлингом ~10 fps и уходят в Rust мостом nativeVideoFrame.

    private static final Object sCamLock = new Object();
    private static volatile Camera sCamera = null;
    private static volatile boolean sVideoWanted = false;
    /** Идёт QR-скан онбординга (камера для кода-приглашения, не для звонка). */
    private static volatile boolean sQrScan = false;
    private static volatile boolean sEncoding = false;
    private static volatile int sCamPreviewW = 0;
    private static volatile int sCamPreviewH = 0;
    private static volatile int sCamRotation = 90;
    private static volatile long sLastFrameMs = 0;
    private static SurfaceTexture sCamDummyTexture = null;
    private static final ExecutorService sVideoExec = Executors.newSingleThreadExecutor();

    /** Включить камеру (видеозвонок): вызывается из Rust по JNI. */
    @SuppressWarnings("unused")
    public static void startVideo() {
        final MeshActivity a = sActivity;
        if (a == null) {
            return;
        }
        a.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                startVideoOnUi(a);
            }
        });
    }

    private static void startVideoOnUi(MeshActivity a) {
        synchronized (sCamLock) {
            sVideoWanted = true;
            if (sCamera != null) {
                return;
            }
            if (a.checkSelfPermission(Manifest.permission.CAMERA)
                    != PackageManager.PERMISSION_GRANTED) {
                a.requestPermissions(new String[] { Manifest.permission.CAMERA }, 2);
                return;
            }
            startCameraOnUi(a, true, 640);
        }
    }

    /** Включить камеру для сканирования QR-кода (онбординг): Rust → JNI. */
    @SuppressWarnings("unused")
    public static void startQrScan() {
        final MeshActivity a = sActivity;
        if (a == null) {
            return;
        }
        a.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                startQrScanOnUi(a);
            }
        });
    }

    private static void startQrScanOnUi(MeshActivity a) {
        synchronized (sCamLock) {
            sQrScan = true;
            if (sCamera != null) {
                return;
            }
            if (a.checkSelfPermission(Manifest.permission.CAMERA)
                    != PackageManager.PERMISSION_GRANTED) {
                a.requestPermissions(new String[] { Manifest.permission.CAMERA }, 3);
                return;
            }
            // Задняя камера + превью покрупнее (до 1280): код читается с расстояния.
            startCameraOnUi(a, false, 1280);
        }
    }

    /** Выключить QR-скан (код отсканирован): Rust → JNI. */
    @SuppressWarnings("unused")
    public static void stopQrScan() {
        sQrScan = false;
        final MeshActivity a = sActivity;
        Runnable stop = new Runnable() {
            @Override
            public void run() {
                // Камеру освобождаем, только если видеозвонок её не использует.
                if (!sVideoWanted) {
                    stopVideoInternal();
                }
            }
        };
        if (a == null) {
            stop.run();
        } else {
            a.runOnUiThread(stop);
        }
    }

    /**
     * Открыть камеру + превью-колбэк. preferFront — фронтальная (звонок) или
     * задняя (QR-скан); maxDim — потолок размера превью (QR нужен крупнее).
     */
    private static void startCameraOnUi(MeshActivity a, boolean preferFront, int maxDim) {
        synchronized (sCamLock) {
            try {
                int camId = 0;
                boolean facingFront = false;
                Camera.CameraInfo info = new Camera.CameraInfo();
                int count = Camera.getNumberOfCameras();
                int wantFacing = preferFront
                        ? Camera.CameraInfo.CAMERA_FACING_FRONT
                        : Camera.CameraInfo.CAMERA_FACING_BACK;
                for (int i = 0; i < count; i++) {
                    Camera.getCameraInfo(i, info);
                    if (info.facing == wantFacing) {
                        camId = i;
                        facingFront = preferFront;
                        break;
                    }
                }
                Camera.getCameraInfo(camId, info);
                Camera cam = Camera.open(camId);
                if (cam == null) {
                    Log.w(TAG, "video: камера недоступна");
                    return;
                }
                Camera.Parameters p = cam.getParameters();
                List<Camera.Size> sizes = p.getSupportedPreviewSizes();
                Camera.Size best = null;
                if (sizes != null && !sizes.isEmpty()) {
                    // Ближайший к 4:3 размер не крупнее maxDim (меньше данных/CPU).
                    float bestScore = Float.MAX_VALUE;
                    for (Camera.Size sz : sizes) {
                        if (sz.width > maxDim || sz.height > maxDim) {
                            continue;
                        }
                        float aspect = (float) sz.width / (float) sz.height;
                        float score = Math.abs(aspect - 4f / 3f) * 10f
                                + Math.abs(sz.width - maxDim) / (float) maxDim;
                        if (score < bestScore) {
                            bestScore = score;
                            best = sz;
                        }
                    }
                    if (best == null) {
                        best = sizes.get(0);
                    }
                    p.setPreviewSize(best.width, best.height);
                    p.setPreviewFormat(ImageFormat.NV21);
                    cam.setParameters(p);
                }
                Camera.Size sz = p.getPreviewSize();
                final int pw = sz.width;
                final int ph = sz.height;
                sCamPreviewW = pw;
                sCamPreviewH = ph;
                // Поворот кадра под текущую ориентацию экрана (портрет).
                int degrees = 0;
                int rot = a.getWindowManager().getDefaultDisplay().getRotation();
                if (rot == android.view.Surface.ROTATION_90) degrees = 90;
                else if (rot == android.view.Surface.ROTATION_180) degrees = 180;
                else if (rot == android.view.Surface.ROTATION_270) degrees = 270;
                int result;
                if (facingFront) {
                    // Без зеркальной инверсии: с ней кадр на собеседнике
                    // перевёрнут вверх головой (проверено на Nothing Phone 2a).
                    result = (info.orientation + degrees) % 360;
                } else {
                    result = (info.orientation - degrees + 360) % 360;
                }
                sCamRotation = result;
                SurfaceTexture dummy = new SurfaceTexture(0);
                sCamDummyTexture = dummy;
                cam.setPreviewTexture(dummy);
                int bufSize = pw * ph * ImageFormat.getBitsPerPixel(ImageFormat.NV21) / 8;
                cam.addCallbackBuffer(new byte[bufSize]);
                cam.setPreviewCallbackWithBuffer(new Camera.PreviewCallback() {
                    @Override
                    public void onPreviewFrame(final byte[] data, Camera camera) {
                        if (data == null) {
                            return;
                        }
                        final boolean qr = sQrScan && !sVideoWanted;
                        long now = SystemClock.uptimeMillis();
                        if ((!sVideoWanted && !qr) || sEncoding || now - sLastFrameMs < 90) {
                            camera.addCallbackBuffer(data);
                            return;
                        }
                        sLastFrameMs = now;
                        sEncoding = true;
                        final byte[] copy = data.clone();
                        final int w = sCamPreviewW;
                        final int h = sCamPreviewH;
                        final int rotation = sCamRotation;
                        camera.addCallbackBuffer(data);
                        sVideoExec.execute(new Runnable() {
                            @Override
                            public void run() {
                                try {
                                    if (qr) {
                                        // QR: сырой NV21 целиком — Rust декодирует rqrr.
                                        nativeQrFrame(copy, w, h, rotation);
                                    } else {
                                        encodeVideoFrame(copy, w, h, rotation);
                                    }
                                } finally {
                                    sEncoding = false;
                                }
                            }
                        });
                    }
                });
                sCamera = cam;
                cam.startPreview();
                Log.i(TAG, "video: камера " + camId + " " + pw + "x" + ph + " rot=" + result);
            } catch (Throwable t) {
                Log.w(TAG, "video: камера не запустилась", t);
                stopVideoInternal();
            }
        }
    }

    private static void encodeVideoFrame(byte[] data, int w, int h, int rotation) {
        if (!sVideoWanted) {
            return;
        }
        try {
            YuvImage yuv = new YuvImage(data, ImageFormat.NV21, w, h, null);
            ByteArrayOutputStream tmp = new ByteArrayOutputStream();
            if (!yuv.compressToJpeg(new Rect(0, 0, w, h), 55, tmp)) {
                return;
            }
            byte[] jpg = tmp.toByteArray();
            Bitmap src = BitmapFactory.decodeByteArray(jpg, 0, jpg.length);
            if (src == null) {
                return;
            }
            boolean swap = (rotation % 180) != 0;
            float srcW = swap ? src.getHeight() : src.getWidth();
            float srcH = swap ? src.getWidth() : src.getHeight();
            float sx = 240f / srcW;
            float sy = 320f / srcH;
            Matrix m = new Matrix();
            m.postRotate(rotation);
            m.postScale(sx, sy);
            Bitmap out = Bitmap.createBitmap(src, 0, 0, src.getWidth(), src.getHeight(), m, true);
            ByteArrayOutputStream baos = new ByteArrayOutputStream();
            out.compress(Bitmap.CompressFormat.JPEG, 45, baos);
            if (out != src) {
                out.recycle();
            }
            src.recycle();
            if (sVideoWanted) {
                nativeVideoFrame(baos.toByteArray());
            }
        } catch (Throwable t) {
            Log.w(TAG, "video: кадр не кодируется", t);
        }
    }

    /** Выключить камеру (конец звонка / видео выкл): вызывается из Rust по JNI. */
    @SuppressWarnings("unused")
    public static void stopVideo() {
        final MeshActivity a = sActivity;
        if (a == null) {
            stopVideoInternal();
            return;
        }
        a.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                stopVideoInternal();
            }
        });
    }

    private static void stopVideoInternal() {
        sVideoWanted = false;
        Camera cam;
        synchronized (sCamLock) {
            cam = sCamera;
            sCamera = null;
        }
        if (cam != null) {
            try {
                cam.setPreviewCallbackWithBuffer(null);
            } catch (Throwable ignored) {
            }
            try {
                cam.stopPreview();
            } catch (Throwable ignored) {
            }
            try {
                cam.release();
            } catch (Throwable ignored) {
            }
        }
        if (sCamDummyTexture != null) {
            try {
                sCamDummyTexture.release();
            } catch (Throwable ignored) {
            }
            sCamDummyTexture = null;
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == 2 && grantResults.length > 0
                && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
            final MeshActivity a = sActivity;
            if (a != null && sVideoWanted) {
                a.runOnUiThread(new Runnable() {
                    @Override
                    public void run() {
                        startVideoOnUi(a);
                    }
                });
            }
        } else if (requestCode == 3 && grantResults.length > 0
                && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
            // Разрешение на камеру для QR-скана онбординга.
            final MeshActivity a = sActivity;
            if (a != null && sQrScan) {
                a.runOnUiThread(new Runnable() {
                    @Override
                    public void run() {
                        startQrScanOnUi(a);
                    }
                });
            }
        } else if (requestCode == 1) {
            // Диалог RECORD_AUDIO (запрошен из Rust, ensure_mic_permission):
            // отдаём итог в native — шина → Message::MicPermissionResult →
            // перезапуск захвата микрофона.
            boolean granted = grantResults.length > 0
                    && grantResults[0] == PackageManager.PERMISSION_GRANTED;
            nativePermissionResult(requestCode, granted);
        }
    }

    @Override
    protected void onDestroy() {
        stopVideoInternal();
        super.onDestroy();
    }

    /** Сохраняем состояние активности перед уничтожением (вызывается системой). */
    @Override
    protected void onSaveInstanceState(Bundle outState) {
        super.onSaveInstanceState(outState);
        // Сохраняем только минимальное состояние, которое может быть использовано
        // при пересоздании активности. Полное восстановление состояния Rust-App
        // осуществляется в android_main через restore_app_state_on_recreate().
    }

    /** Нативные методы — экспорты в apps/voice/src/ime_bridge.rs (статические: + jclass). */
    private static native void nativeInit();

    private static native void nativeCommitText(String text);

    private static native void nativeDeleteSurrounding(int before, int after);

    private static native void nativeEditorAction(int action);

    /** Window insets (физ. px), ime — высота клавиатуры. Экспорт android_insets.rs. */
    private static native void nativeSetInsets(int left, int top, int right, int bottom, int ime);

    /** Плотность экрана (density) — для перевода физ. px в логические px. */
    private static native void nativeSetDensity(float density);

    /** Видеокадр (JPEG) с камеры — экспорт video.rs. */
    private static native void nativeVideoFrame(byte[] data);

    /** Кадр QR-скана (сырой NV21 + размеры + поворот) — экспорт video.rs. */
    private static native void nativeQrFrame(byte[] nv21, int w, int h, int rotation);

    /** Итог диалога RECORD_AUDIO (requestCode 1) — экспорт perm_bridge.rs. */
    private static native void nativePermissionResult(int requestCode, boolean granted);
}