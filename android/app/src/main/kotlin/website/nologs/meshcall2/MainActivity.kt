package website.nologs.meshcall2

import android.content.Intent
import android.net.Uri
import android.provider.ContactsContract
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
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "meshcall/contacts")
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    // Телефонная книга: [{name, phones: [...]}].
                    "getContacts" -> {
                        try {
                            val names = LinkedHashMap<String, String>()
                            val phones = HashMap<String, MutableList<String>>()
                            val projection = arrayOf(
                                ContactsContract.CommonDataKinds.Phone.CONTACT_ID,
                                ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME,
                                ContactsContract.CommonDataKinds.Phone.NUMBER,
                            )
                            val cursor = contentResolver.query(
                                ContactsContract.CommonDataKinds.Phone.CONTENT_URI,
                                projection,
                                null,
                                null,
                                "${ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME} ASC",
                            )
                            cursor?.use { c ->
                                val idIdx = c.getColumnIndex(ContactsContract.CommonDataKinds.Phone.CONTACT_ID)
                                val nameIdx = c.getColumnIndex(ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME)
                                val numIdx = c.getColumnIndex(ContactsContract.CommonDataKinds.Phone.NUMBER)
                                while (c.moveToNext()) {
                                    if (idIdx < 0 || nameIdx < 0 || numIdx < 0) continue
                                    val id = c.getString(idIdx) ?: continue
                                    val name = c.getString(nameIdx) ?: ""
                                    val number = c.getString(numIdx) ?: continue
                                    if (number.isBlank()) continue
                                    names[id] = name
                                    val list = phones.getOrPut(id) { mutableListOf() }
                                    if (!list.contains(number)) list.add(number)
                                }
                            }
                            val out = ArrayList<Map<String, Any>>()
                            for ((id, name) in names) {
                                val list = phones[id] ?: continue
                                if (list.isEmpty()) continue
                                out.add(mapOf("name" to name, "phones" to list))
                            }
                            result.success(out)
                        } catch (e: SecurityException) {
                            result.error("permission", "Нет доступа к контактам", e.message)
                        } catch (e: Exception) {
                            result.error("contacts", e.message, null)
                        }
                    }
                    else -> result.notImplemented()
                }
            }
    }
}