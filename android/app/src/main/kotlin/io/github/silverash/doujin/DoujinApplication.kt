package io.github.silverash.doujin

import android.app.Application
import coil.ImageLoader
import coil.ImageLoaderFactory
import okhttp3.OkHttpClient

/** 曲库允许明文连接，但封面和头像重定向时仍须保持 HTTPS。 */
class DoujinApplication : Application(), ImageLoaderFactory {
    override fun newImageLoader(): ImageLoader = ImageLoader.Builder(this)
        .okHttpClient { OkHttpClient.Builder().followSslRedirects(false).build() }
        .build()
}
