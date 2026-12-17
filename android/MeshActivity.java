package org.meshcall;

import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.graphics.Insets;
import android.os.Bundle;
import android.os.Handler;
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

    /** Нативные методы — экспорты в apps/voice/src/ime_bridge.rs (статические: + jclass). */
    private static native void nativeInit();

    private static native void nativeCommitText(String text);

    private static native void nativeDeleteSurrounding(int before, int after);

    private static native void nativeEditorAction(int action);

    /** Window insets (физ. px), ime — высота клавиатуры. Экспорт android_insets.rs. */
    private static native void nativeSetInsets(int left, int top, int right, int bottom, int ime);

    /** Плотность экрана (density) — для перевода физ. px в логические px. */
    private static native void nativeSetDensity(float density);
}