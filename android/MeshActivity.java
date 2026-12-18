package org.meshcall;

import android.Manifest;
import android.app.Dialog;
import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.Insets;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.SurfaceTexture;
import android.graphics.YuvImage;
import android.hardware.Camera;
import android.os.Bundle;
import android.os.Handler;
import android.os.SystemClock;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.text.SpannableStringBuilder;
import android.util.Log;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.TextView;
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

    /** Зеркало редактируемого буфера активного поля (только main thread). */
    private static final SpannableStringBuilder sImeEditable = new SpannableStringBuilder();

    /** Синхронизация значения/выделения из Rust (вызывается по JNI). */
    @SuppressWarnings("unused")
    public static void syncImeState(final String text, final int selStart, final int selEnd) {
        final MeshActivity a = sActivity;
        Runnable r = new Runnable() {
            @Override
            public void run() {
                String val = text != null ? text : "";
                sImeEditable.clear();
                sImeEditable.append(val);
                int len = sImeEditable.length();
                int s = Math.max(0, Math.min(selStart, len));
                int e = Math.max(0, Math.min(selEnd, len));
                Selection.setSelection(sImeEditable, s, e);
                MeshEdit edit = sEditor;
                if (edit != null) {
                    InputMethodManager imm = (InputMethodManager)
                        a.getSystemService(Context.INPUT_METHOD_SERVICE);
                    if (imm != null) {
                        imm.updateSelection(edit, s, e, -1, -1);
                    }
                }
            }
        };
        if (a != null) {
            a.runOnUiThread(r);
        } else {
            r.run();
        }
    }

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
     * InputConnection поверх зеркала `sImeEditable`: BaseInputConnection сам
     * ведёт текст, composing-спаны, selection и запросы getTextBefore/After/
     * Selected/SurroundingText, а мы после каждой мутации отдаём полное
     * состояние в Rust (nativeImeState) и обрабатываем аппаратные клавиши.
     */
    static class MeshInputConnection extends BaseInputConnection {
        MeshInputConnection(View targetView) {
            super(targetView, true);
        }

        @Override
        public Editable getEditable() {
            return sImeEditable;
        }

        private static void sendState() {
            String text = sImeEditable.toString();
            int a = Selection.getSelectionStart(sImeEditable);
            int b = Selection.getSelectionEnd(sImeEditable);
            if (a < 0) a = 0;
            if (b < 0) b = 0;
            nativeImeState(text, a, b);
        }

        @Override
        public boolean commitText(CharSequence text, int newCursorPos) {
            boolean r = super.commitText(text != null ? text : "", newCursorPos);
            sendState();
            return r;
        }

        @Override
        public boolean setComposingText(CharSequence text, int newCursorPos) {
            boolean r = super.setComposingText(text != null ? text : "", newCursorPos);
            sendState();
            return r;
        }

        @Override
        public boolean setComposingRegion(int start, int end) {
            boolean r = super.setComposingRegion(start, end);
            sendState();
            return r;
        }

        @Override
        public boolean finishComposingText() {
            boolean r = super.finishComposingText();
            sendState();
            return r;
        }

        @Override
        public boolean deleteSurroundingText(int beforeLength, int afterLength) {
            boolean r = super.deleteSurroundingText(beforeLength, afterLength);
            sendState();
            return r;
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int beforeLength, int afterLength) {
            boolean r = super.deleteSurroundingTextInCodePoints(beforeLength, afterLength);
            sendState();
            return r;
        }

        @Override
        public boolean setSelection(int start, int end) {
            boolean r = super.setSelection(start, end);
            sendState();
            return r;
        }

        private static void deleteBackward() {
            Editable ed = sImeEditable;
            int a = Math.min(Selection.getSelectionStart(ed), Selection.getSelectionEnd(ed));
            int b = Math.max(Selection.getSelectionStart(ed), Selection.getSelectionEnd(ed));
            if (a < 0 || b < 0) {
                return;
            }
            if (a != b) {
                ed.delete(a, b);
                Selection.setSelection(ed, a);
            } else if (a > 0) {
                int start = a - 1;
                if (start > 0
                        && Character.isLowSurrogate(ed.charAt(start))
                        && Character.isHighSurrogate(ed.charAt(start - 1))) {
                    start -= 1;
                }
                ed.delete(start, a);
                Selection.setSelection(ed, start);
            }
            sendState();
        }

        private static void deleteForward() {
            Editable ed = sImeEditable;
            int a = Math.min(Selection.getSelectionStart(ed), Selection.getSelectionEnd(ed));
            int b = Math.max(Selection.getSelectionStart(ed), Selection.getSelectionEnd(ed));
            if (a < 0 || b < 0) {
                return;
            }
            if (a != b) {
                ed.delete(a, b);
                Selection.setSelection(ed, a);
            } else if (a < ed.length()) {
                int end = a + 1;
                if (end < ed.length()
                        && Character.isHighSurrogate(ed.charAt(a))
                        && Character.isLowSurrogate(ed.charAt(end))) {
                    end += 1;
                }
                ed.delete(a, end);
                Selection.setSelection(ed, a);
            }
            sendState();
        }

        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            if (event.getAction() == KeyEvent.ACTION_DOWN) {
                int key = event.getKeyCode();
                if (key == KeyEvent.KEYCODE_DEL) {
                    deleteBackward();
                    return true;
                }
                if (key == KeyEvent.KEYCODE_FORWARD_DEL) {
                    deleteForward();
                    return true;
                }
                if (key == KeyEvent.KEYCODE_ENTER
                        || key == KeyEvent.KEYCODE_NUMPAD_ENTER) {
                    nativeEditorAction(EditorInfo.IME_ACTION_DONE);
                    return true;
                }
                int c = event.getUnicodeChar();
                if (c != 0 && !Character.isISOControl(c)) {
                    commitText(new String(Character.toChars(c)), 1);
                    return true;
                }
            } else if (event.getAction() == KeyEvent.ACTION_UP) {
                int key = event.getKeyCode();
                if (key == KeyEvent.KEYCODE_DEL
                        || key == KeyEvent.KEYCODE_FORWARD_DEL
                        || key == KeyEvent.KEYCODE_ENTER
                        || key == KeyEvent.KEYCODE_NUMPAD_ENTER) {
                    return true;
                }
            }
            return false;
        }

        @Override
        public boolean performEditorAction(int editorAction) {
            nativeEditorAction(editorAction);
            return true;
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

    // ─── Оверлей QR-скана: живое превью + рамка + «Отмена» ───
    // Отдельное окно Dialog поверх NativeActivity: iced рисует в ANativeWindow
    // активности, поэтому View в decor под ним не видно. SurfaceView — превью
    // камеры напрямую в свою поверхность (без требования HW-ускорения).
    private static volatile Dialog sQrDialog = null;
    private static volatile SurfaceView sQrPreview = null;
    private static volatile SurfaceHolder sQrHolder = null;
    private static volatile TextView sQrHint = null;

    private static int dp(Context c, float v) {
        return Math.round(v * c.getResources().getDisplayMetrics().density);
    }

    /** Затемнение вокруг квадрата сканирования + белая рамка (без PorterDuff). */
    static class QrOverlayView extends View {
        private final Paint dim = new Paint();
        private final Paint frame = new Paint(Paint.ANTI_ALIAS_FLAG);

        QrOverlayView(Context c) {
            super(c);
            dim.setColor(0x99000000);
            frame.setColor(Color.WHITE);
            frame.setStyle(Paint.Style.STROKE);
            frame.setStrokeWidth(dp(c, 3));
        }

        @Override
        protected void onDraw(Canvas canvas) {
            int w = getWidth();
            int h = getHeight();
            int side = (int) (Math.min(w, h) * 0.62f);
            float left = (w - side) / 2f;
            float top = (h - side) / 2f;
            canvas.drawRect(0, 0, w, top, dim);
            canvas.drawRect(0, top + side, w, h, dim);
            canvas.drawRect(0, top, left, top + side, dim);
            canvas.drawRect(left + side, top, w, top + side, dim);
            float r = dp(getContext(), 6);
            canvas.drawRoundRect(left, top, left + side, top + side, r, r, frame);
        }
    }

    private static void reportQrStatus(final String msg) {
        final MeshActivity a = sActivity;
        Runnable r = new Runnable() {
            @Override
            public void run() {
                nativeQrStatus(msg);
                TextView hint = sQrHint;
                if (hint != null) {
                    hint.setText(msg);
                }
            }
        };
        if (a != null) {
            a.runOnUiThread(r);
        } else {
            r.run();
        }
    }

    /** Показать полноэкранное превью сканера (Dialog поверх NativeActivity). */
    private static void showQrOverlay(final MeshActivity a) {
        if (sQrDialog != null) {
            return;
        }
        final FrameLayout root = new FrameLayout(a);
        root.setBackgroundColor(Color.BLACK);

        final SurfaceView sv = new SurfaceView(a);
        sv.getHolder().addCallback(new SurfaceHolder.Callback() {
            @Override
            public void surfaceCreated(SurfaceHolder holder) {
                sQrHolder = holder;
                if (sQrPreview != null) {
                    layoutQrPreview(a, sCamRotation);
                }
                if (!sQrScan || sActivity == null) {
                    return;
                }
                synchronized (sCamLock) {
                    if (!sQrScan || sActivity == null) {
                        return;
                    }
                    if (a.checkSelfPermission(Manifest.permission.CAMERA)
                            != PackageManager.PERMISSION_GRANTED) {
                        reportQrStatus("нет разрешения на камеру");
                        return;
                    }
                    if (sCamera != null) {
                        if (sVideoWanted) {
                            reportQrStatus("камера занята видеозвонком");
                            return;
                        }
                        stopVideoInternal();
                    }
                    startCameraOnUi(a, false, 1280);
                }
            }

            @Override
            public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {}

            @Override
            public void surfaceDestroyed(SurfaceHolder holder) {
                if (sQrHolder == holder) {
                    sQrHolder = null;
                }
            }
        });
        root.addView(sv, new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT,
            Gravity.CENTER));

        root.addView(new QrOverlayView(a), new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT));

        TextView hint = new TextView(a);
        hint.setText("Наведите камеру на QR-код");
        hint.setTextColor(Color.WHITE);
        hint.setTextSize(16f);
        hint.setGravity(Gravity.CENTER);
        FrameLayout.LayoutParams hlp = new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.TOP | Gravity.CENTER_HORIZONTAL);
        hlp.topMargin = dp(a, 72);
        hlp.leftMargin = dp(a, 24);
        hlp.rightMargin = dp(a, 24);
        root.addView(hint, hlp);

        Button cancel = new Button(a);
        cancel.setText("Отмена");
        cancel.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                nativeQrCancel();
            }
        });
        FrameLayout.LayoutParams blp = new FrameLayout.LayoutParams(
            dp(a, 180), FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        blp.bottomMargin = dp(a, 72);
        root.addView(cancel, blp);

        sQrPreview = sv;
        sQrHint = hint;
        try {
            Dialog dlg = new Dialog(a, android.R.style.Theme_Black_NoTitleBar_Fullscreen);
            dlg.requestWindowFeature(Window.FEATURE_NO_TITLE);
            dlg.setCancelable(true);
            dlg.setOnCancelListener(new android.content.DialogInterface.OnCancelListener() {
                @Override
                public void onCancel(android.content.DialogInterface dialog) {
                    nativeQrCancel();
                }
            });
            dlg.setContentView(root);
            Window w = dlg.getWindow();
            if (w != null) {
                w.setLayout(WindowManager.LayoutParams.MATCH_PARENT,
                        WindowManager.LayoutParams.MATCH_PARENT);
            }
            sQrDialog = dlg;
            dlg.show();
        } catch (Throwable t) {
            Log.w(TAG, "qr: оверлей не показан", t);
            sQrDialog = null;
            sQrPreview = null;
            sQrHint = null;
        }
    }

    /** Размер SurfaceView под экран с учётом ориентации превью (портрет 3:4). */
    private static void layoutQrPreview(MeshActivity a, int rotation) {
        SurfaceView sv = sQrPreview;
        if (sv == null) {
            return;
        }
        int sw = a.getResources().getDisplayMetrics().widthPixels;
        FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) sv.getLayoutParams();
        if (Math.abs(rotation % 180) == 90) {
            lp.width = sw;
            lp.height = sw * 4 / 3;
        } else {
            lp.width = sw;
            lp.height = sw * 3 / 4;
        }
        lp.gravity = Gravity.CENTER;
        sv.setLayoutParams(lp);
    }

    private static void hideQrOverlay() {
        final Dialog dlg = sQrDialog;
        sQrDialog = null;
        sQrPreview = null;
        sQrHint = null;
        sQrHolder = null;
        if (dlg == null) {
            return;
        }
        Runnable r = new Runnable() {
            @Override
            public void run() {
                try {
                    if (dlg.isShowing()) {
                        dlg.dismiss();
                    }
                } catch (Throwable ignored) {
                }
            }
        };
        final MeshActivity a = sActivity;
        if (a != null) {
            a.runOnUiThread(r);
        } else {
            r.run();
        }
    }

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
            // Превью до 1280 по большей стороне — больше детализации до
            // даунскейла в encodeVideoFrame (было 640).
            startCameraOnUi(a, true, 1280);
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
            if (a.checkSelfPermission(Manifest.permission.CAMERA)
                    != PackageManager.PERMISSION_GRANTED) {
                reportQrStatus("нет разрешения на камеру");
                a.requestPermissions(new String[] { Manifest.permission.CAMERA }, 3);
                return;
            }
            showQrOverlay(a);
            if (sVideoWanted) {
                reportQrStatus("камера занята видеозвонком");
                return;
            }
            if (sCamera != null) {
                // Уже сканируем с превью — не переоткрываем.
                if (sQrHolder != null) {
                    return;
                }
                // Камера открыта без превью-поверхности — переоткрываем под QR.
                stopVideoInternal();
            }
            if (sQrHolder == null) {
                // Ждём surfaceCreated от SurfaceView.
                reportQrStatus("запуск камеры…");
                return;
            }
            // Задняя камера + превью покрупнее (до 1280): код читается с расстояния.
            startCameraOnUi(a, false, 1280);
        }
    }

    /** Выключить QR-скан (код отсканирован / отмена): Rust → JNI. */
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
                hideQrOverlay();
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
            if (sCamera != null) {
                return;
            }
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
                // Автофокус: continuous picture → continuous video → auto.
                // Без него превью мылит и QR не ловится с первого раза.
                List<String> focusModes = p.getSupportedFocusModes();
                if (focusModes != null) {
                    if (focusModes.contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE)) {
                        p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
                    } else if (focusModes.contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO)) {
                        p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO);
                    } else if (focusModes.contains(Camera.Parameters.FOCUS_MODE_AUTO)) {
                        p.setFocusMode(Camera.Parameters.FOCUS_MODE_AUTO);
                    }
                }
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
                if (!preferFront && sQrScan && sQrHolder != null) {
                    // QR-скан: живое превью в SurfaceView (поворот камерой) + размер.
                    cam.setDisplayOrientation(result);
                    cam.setPreviewDisplay(sQrHolder);
                    layoutQrPreview(a, result);
                } else {
                    SurfaceTexture dummy = new SurfaceTexture(0);
                    sCamDummyTexture = dummy;
                    cam.setPreviewTexture(dummy);
                }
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
                // Первичный захват фокуса (для AUTO-режима; continuous и так
                // наводится, но вызов не вреден и ускоряет первый кадр).
                try {
                    cam.autoFocus(null);
                } catch (Throwable ignored) {
                }
                if (sQrScan && !sVideoWanted) {
                    TextView hint = sQrHint;
                    if (hint != null) {
                        hint.setText("Наведите камеру на QR-код");
                    }
                }
                Log.i(TAG, "video: камера " + camId + " " + pw + "x" + ph + " rot=" + result);
            } catch (Throwable t) {
                Log.w(TAG, "video: камера не запустилась", t);
                if (sQrScan) {
                    reportQrStatus("камера недоступна");
                }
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
            // Промежуточное качество повышено (55→75): лучший источник для
            // даунскейла, меньше артефактов после пережатия.
            if (!yuv.compressToJpeg(new Rect(0, 0, w, h), 75, tmp)) {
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
            // Целевое разрешение поднято 240x320 → 480x640 (то же 3:4, но
            // 2x линейно / 4x пикселей) — заметно чётче картинка.
            float sx = 480f / srcW;
            float sy = 640f / srcH;
            Matrix m = new Matrix();
            m.postRotate(rotation);
            m.postScale(sx, sy);
            Bitmap out = Bitmap.createBitmap(src, 0, 0, src.getWidth(), src.getHeight(), m, true);
            ByteArrayOutputStream baos = new ByteArrayOutputStream();
            // Финальное качество 45 → 70 (было слишком «мыльным»).
            out.compress(Bitmap.CompressFormat.JPEG, 70, baos);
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
        } else if (requestCode == 3) {
            // Разрешение на камеру для QR-скана онбординга.
            boolean granted = grantResults.length > 0
                    && grantResults[0] == PackageManager.PERMISSION_GRANTED;
            final MeshActivity a = sActivity;
            if (!granted) {
                stopQrScan();
                reportQrStatus("нет разрешения на камеру");
            } else if (a != null && sQrScan) {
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
        hideQrOverlay();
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

    /** Полное состояние буфера IME из Java-зеркала (текст + выделение UTF-16). */
    private static native void nativeImeState(String text, int selStart, int selEnd);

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

    /** Статус/ошибка QR-скана — экспорт video.rs. */
    private static native void nativeQrStatus(String text);

    /** Кнопка «Отмена» в оверлее QR-скана — экспорт video.rs. */
    private static native void nativeQrCancel();
}