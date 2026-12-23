package website.nologs.meshcall2

import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.core.content.FileProvider
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File

class MainActivity : FlutterActivity() {
    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "meshcall/update")
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    // Установленная версия (versionCode/versionName из PackageInfo).
                    "getVersion" -> {
                        val pkg = packageManager.getPackageInfo(packageName, 0)
                        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                            pkg.longVersionCode
                        } else {
                            @Suppress("DEPRECATION")
                            pkg.versionCode.toLong()
                        }
                        result.success(mapOf("versionCode" to code, "versionName" to pkg.versionName))
                    }
                    // Передать скачанный APK системному установщику (FileProvider URI).
                    "installApk" -> {
                        val path = call.argument<String>("path")
                        if (path == null) {
                            result.error("no_path", "Не передан путь к APK", null)
                            return@setMethodCallHandler
                        }
                        val file = File(path)
                        if (!file.exists()) {
                            result.error("no_file", "Файл не найден: $path", null)
                            return@setMethodCallHandler
                        }
                        try {
                            val uri: Uri =
                                FileProvider.getUriForFile(this, "$packageName.fileprovider", file)
                            android.util.Log.i("meshcall/update", "installApk: $uri")
                            val intent = Intent(Intent.ACTION_VIEW).apply {
                                setDataAndType(uri, "application/vnd.android.package-archive")
                                addFlags(
                                    Intent.FLAG_GRANT_READ_URI_PERMISSION or
                                        Intent.FLAG_ACTIVITY_NEW_TASK,
                                )
                            }
                            startActivity(intent)
                            result.success(true)
                        } catch (e: Exception) {
                            android.util.Log.e("meshcall/update", "installApk failed", e)
                            result.error("install_failed", e.message, null)
                        }
                    }
                    else -> result.notImplemented()
                }
            }
    }
}