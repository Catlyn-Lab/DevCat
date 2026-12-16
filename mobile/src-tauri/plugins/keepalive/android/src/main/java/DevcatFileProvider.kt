package dev.devcat.keepalive

import androidx.core.content.FileProvider

/**
 * The FileProvider for the files DevCat saves in `<cache>/open/`. It is a class of its own, so its
 * manifest entry doesn't clash with the FileProvider that Tauri's app manifest declares.
 */
class DevcatFileProvider : FileProvider()
