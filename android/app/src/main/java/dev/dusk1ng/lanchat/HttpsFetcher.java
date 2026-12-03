package dev.dusk1ng.lanchat;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URI;
import java.net.URL;
import java.util.function.LongConsumer;

/** The update network: HTTPS only, every body capped, redirects limited to HTTPS by the platform. */
final class HttpsFetcher implements UpdateController.Http {
    @Override
    public byte[] getBytes(URI uri, int maxBytes) throws IOException {
        HttpURLConnection connection = open(uri);
        try (InputStream input = connection.getInputStream(); ByteArrayOutputStream output = new ByteArrayOutputStream()) {
            copy(input, output, maxBytes, bytes -> { });
            return output.toByteArray();
        } finally {
            connection.disconnect();
        }
    }

    @Override
    public void download(URI uri, File target, long maxBytes, LongConsumer progress) throws IOException {
        HttpURLConnection connection = open(uri);
        try (InputStream input = connection.getInputStream(); OutputStream output = new FileOutputStream(target)) {
            copy(input, output, maxBytes, progress);
        } finally {
            connection.disconnect();
        }
    }

    private static HttpURLConnection open(URI uri) throws IOException {
        if (!"https".equals(uri.getScheme())) throw new IOException("更新地址须为 HTTPS");
        URL url = uri.toURL();
        HttpURLConnection connection = (HttpURLConnection) url.openConnection();
        connection.setConnectTimeout(15000);
        connection.setReadTimeout(30000);
        connection.setInstanceFollowRedirects(true);
        int status = connection.getResponseCode();
        if (status != HttpURLConnection.HTTP_OK) {
            connection.disconnect();
            throw new IOException("服务器返回 " + status);
        }
        return connection;
    }

    private static void copy(InputStream input, OutputStream output, long maxBytes, LongConsumer progress) throws IOException {
        byte[] buffer = new byte[16 * 1024];
        long total = 0;
        for (int read = input.read(buffer); read >= 0; read = input.read(buffer)) {
            total += read;
            if (total > maxBytes) throw new IOException("下载内容超过预期大小");
            output.write(buffer, 0, read);
            progress.accept(total);
        }
    }
}
