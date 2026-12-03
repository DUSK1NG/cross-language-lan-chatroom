package dev.dusk1ng.lanchat;

/** Vectors produced with Node's crypto module (BLAKE2b, Ed25519) and the pinned Tauri signer (minisign). */
final class MinisignVectors {
    private MinisignVectors() {}

    /** Bytes (i * 31 + 7) % 251, as used for the BLAKE2b and the signed payload vectors. */
    static byte[] pattern(int length) {
        byte[] data = new byte[length];
        for (int i = 0; i < length; i++) data[i] = (byte) ((i * 31 + 7) % 251);
        return data;
    }

    /** Bytes (i * 17 + 3) % 253, as used for the Ed25519 messages. */
    static byte[] message(int length) {
        byte[] data = new byte[length];
        for (int i = 0; i < length; i++) data[i] = (byte) ((i * 17 + 3) % 253);
        return data;
    }

    record Blake(int length, String hash) {}
    record Ed(int length, String key, String signature) {}

    static final Blake[] BLAKE = {
        new Blake(0, "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce"),
        new Blake(1, "dc19b62fbd4e480a12134892649b0c86c21540830bf61aa81e7e13868e7d23ed78ed66b94f6ea8bb779261b98782745fc85ad1dfe9b07859ed77c28b94eaac85"),
        new Blake(3, "57dabe5d7fb368a51f996e86e6d682e615ba736a219b5edd5a4374fe2b7bea42d7889c0dfec6d3f47717738e3479a688c233f6bf296e6b78b542959ba047cfd3"),
        new Blake(127, "5f8a41fd3d5b287842ed67efbadb3fd81b1abf3bc6baa74a071e982f0031ea2410faf6ec945fac25a40cb02878c15d7210059d4fdee1eac0e2d33e9a9de4e23e"),
        new Blake(128, "5c23d3ea3ad7b5fb06cc11fbc3688899878ac3d23c38253231fa9377f0ddd1e01b65eb9822d685eaea423aff18d1c08a2d9cb13659bd4ae2f5862d1e10d80bcc"),
        new Blake(129, "87e5ad731dac5faee8b3aa3b44dcd7a0848a94efcf43d633e1a399877b8c64f0b2973e6f23f9c66f0f3e4edd9129aa5017ff0cda2d0840eeeff3323d383869d1"),
        new Blake(255, "21a3acc0e0f2cc295ec33bf73c37d4503e281da4e73132ba0b63821ca6f3e85287e0297f05af5174dd1996e8b1351813c97c2e2f9870c965100b8469f967f86a"),
        new Blake(256, "f0312ea06eae3fac76813dbd7f249d7fa53175a0f94cc1ef7a112867a15f44b92a50a9a6c182840d8872eb2ec964d419f13e2caf9aaa63b43f17b90c23def8ce"),
        new Blake(1000, "d9d6d77e0408eef086662db306f66af8852e2c70cebbf2e43ccb33c99499687b7a43897b49716c13096986f090042091052ff2c30a095c246fd4c56f16dd1ee8"),
        new Blake(5000, "1f6f84861f7df36e334f806b29d333518023e2d298ace0d046278b03eb52e512fe9d131d445edebb81fac2dc6bc1768118e138ff1dfe3e60da0e0b9cc4f92393")
    };

    static final Ed[] ED = {
        new Ed(0, "58eec94c8505b62c9d60c83df772c0df4e0cf2f4f12d19bace6fad6dab4c482a", "9cdf3376ba1a1f4a4d4df4d138de531eeba79d3474e1acd80fbe14465997bb9b3fd5620c0ceba1eeb66c1b1ff336337da96d40c8421949a68db719094cc2a600"),
        new Ed(1, "f6d42a1b466eb78eed0b66c46a74d07747b057861d9fbb660df2ffeba72c2f7c", "f3998855270e98634eb4ea620006165892e2c3d7ed57036eaaff32da5c869d383ffed85da4f5ca17c01230b4218793ab61e9d1d9b4b80c00ed99d10f1aac7302"),
        new Ed(64, "bf0704a11db15fc2f640fc32ce98410e238be10c2d80bf419b5a26b1179fdb1f", "8b20c4f993efe0db5c5850799b2f9178c60f498af98ba845343dbe8ba0c59bbb7dab860f6e48c412d9f528baf4999a3d7cdf4041f9f8f337c80a8b4cc4b4660c"),
        new Ed(300, "27dd4302096bf959ce7299f91b0d573dc54352c8b7d87c88c67cee314d344335", "6faf7c05853869f9414ce62c194a5edd78de22574520025d0bbf706188668b9c84a013ac527b3684c2e5eec7fc678e7dc9c9a7ba2fdb1440cc7946e6ed5da000")
    };

    /** The first non-empty vector with S replaced by S + L: the same equation, but not canonical. */
    static final Ed MALLEABLE = new Ed(1, "f6d42a1b466eb78eed0b66c46a74d07747b057861d9fbb660df2ffeba72c2f7c", "f3998855270e98634eb4ea620006165892e2c3d7ed57036eaaff32da5c869d382cd2cebabe58dd6f96af2757008172c061e9d1d9b4b80c00ed99d10f1aac7312");

    /** Public key files as the Tauri CLI writes them (base64 of the two-line minisign file). */
    static final String PUBLIC_KEY = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDZFODEyMEJBNjQxNTIzQjcKUldTM0l4Vmt1aUNCYm9FeDV6RmtBT0RwbWlwRHB0eXJFL0lQcGVuUUorL09HemY3UlY4SnBVelQK";
    static final String OTHER_PUBLIC_KEY = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEIzREJCNkQxMDIzMTA3QUUKUldTdUJ6RUMwYmJic3lvaWRHS2ZpbFd0blFVUklsRW05WkY1cklUYUUzaklxWHlkZHlxTTZlQSsK";

    /** Signature of pattern(5000) made with PUBLIC_KEY's secret key, trusted comment version:1.4.9. */
    static final String PAYLOAD_SIGNATURE = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTM0l4Vmt1aUNCYmk3TE5ORjdWQUlnczBWSmQvd2RQajRmY0w5dlNERVNDS1ljZTBoUDF2bE5nWXRtZ211VnRwZzl0SzhVSTVDWGhJc3Jyd2U4Zk5rZEVic0pZWTNvbmdvPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk2Mjg4MTM5CWZpbGU6cGF5bG9hZC5iaW4JdmVyc2lvbjoxLjQuOQo1a1d0R0Zib2o3bm5FOXRRM1BBdjhXZEVoNFRpV1FTRmlYdzJVMnpXcFBKaXcwMXRTUSs5N05wNTJvemNCQWdidFVOTWwwUHAvNUdiR3NvR21OVUNEUT09Cg==";
}
