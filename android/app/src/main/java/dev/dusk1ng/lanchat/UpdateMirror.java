package dev.dusk1ng.lanchat;

import java.io.IOException;
import java.net.URI;

/**
 * Prefix mirror: the mirror serves {@code <prefix><official https URL>}. It is only a transport.
 * Whatever it serves is checked against the minisign signature afterwards, so a wrong or hostile
 * mirror can only make an update fail.
 */
final class UpdateMirror {
    static final String DEFAULT_PREFIX = "https://dl.dusk1ng.dev/";

    private UpdateMirror() {}

    /** The mirror prefix in force and whether it was given explicitly rather than taken from the build. */
    record Prefix(URI url, boolean overridden) {
        static Prefix of(String overridden) throws IOException {
            String explicit = overridden == null || overridden.isBlank() ? null : overridden.strip();
            String text = explicit == null ? DEFAULT_PREFIX : explicit;
            URI url;
            try {
                url = new URI(text);
            } catch (java.net.URISyntaxException error) {
                throw new IOException("镜像前缀无效", error);
            }
            if (!"https".equals(url.getScheme()) || url.getHost() == null || url.getRawUserInfo() != null
                    || url.getRawQuery() != null || url.getRawFragment() != null || !text.endsWith("/")) {
                throw new IOException("镜像前缀须为以 / 结尾的 HTTPS 地址");
            }
            return new Prefix(url, explicit != null);
        }
    }

    private static void requireHttps(URI url) throws IOException {
        if (!"https".equals(url.getScheme()) || url.getHost() == null || url.getRawUserInfo() != null) {
            throw new IOException("更新地址须为 HTTPS");
        }
    }

    /** {@code <prefix><official>}, e.g. {@code https://dl.dusk1ng.dev/https://github.com/…}. */
    static URI throughMirror(Prefix prefix, URI official) throws IOException {
        requireHttps(official);
        try {
            return new URI(prefix.url() + official.toString());
        } catch (java.net.URISyntaxException error) {
            throw new IOException("镜像地址无效", error);
        }
    }

    /** Where the update manifest is read from. */
    static URI manifestEndpoint(UpdateSource source, URI channel, Prefix prefix) throws IOException {
        requireHttps(channel);
        return source == UpdateSource.GITHUB ? channel : throughMirror(prefix, channel);
    }

    /**
     * Where the installer is downloaded from. With the mirror source, an explicit prefix wins; else
     * the link the manifest advertises is used when it names the same file; else the default prefix.
     */
    static URI downloadUri(UpdateSource source, URI official, String manifestMirror, Prefix prefix) throws IOException {
        requireHttps(official);
        if (source == UpdateSource.GITHUB) return official;
        if (prefix.overridden() || manifestMirror == null) return throughMirror(prefix, official);
        URI advertised;
        try {
            advertised = new URI(manifestMirror);
        } catch (java.net.URISyntaxException error) {
            throw new IOException("清单里的镜像地址无效", error);
        }
        requireHttps(advertised);
        if (!fileName(advertised).equals(fileName(official))) throw new IOException("清单里的镜像地址与安装包不匹配");
        return advertised;
    }

    private static String fileName(URI url) {
        String path = url.getRawPath() == null ? "" : url.getRawPath();
        return path.substring(path.lastIndexOf('/') + 1);
    }
}
