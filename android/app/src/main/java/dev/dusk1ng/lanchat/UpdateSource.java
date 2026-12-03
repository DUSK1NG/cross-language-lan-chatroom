package dev.dusk1ng.lanchat;

import java.io.IOException;

/** Where the app looks for an update: GitHub releases, or the mirror for networks that cannot reach them. */
enum UpdateSource {
    GITHUB("github", "GitHub 官方源"),
    MIRROR("mirror", "国内镜像源");

    private final String id;
    private final String label;

    UpdateSource(String id, String label) {
        this.id = id;
        this.label = label;
    }

    String id() {
        return id;
    }

    String label() {
        return label;
    }

    static UpdateSource parse(String text) throws IOException {
        for (UpdateSource source : values()) {
            if (source.id.equals(text)) return source;
        }
        throw new IOException("未知的更新源 " + text);
    }
}
