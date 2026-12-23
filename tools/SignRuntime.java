import java.nio.file.Files;
import java.nio.file.Path;
import java.security.KeyStore;
import java.security.PrivateKey;
import java.security.Signature;

// Detached signature keeps the ARM64 ELF byte-identical to the verified CLI.
class SignRuntime {
    public static void main(String[] args) throws Exception {
        var password = "android".toCharArray();
        var store = KeyStore.getInstance(Path.of(args[0]).toFile(), password);
        var signer = Signature.getInstance("SHA256withRSA");
        var binary = Path.of(args[1]);
        var signature = Path.of(args[2]);
        if (args.length == 3) {
            signer.initSign((PrivateKey)store.getKey("black", password));
            signer.update(Files.readAllBytes(binary));
            Files.write(signature, signer.sign());
        } else if (args.length != 4 || !args[3].equals("--verify")) {
            throw new IllegalArgumentException("expected key, ELF, signature and optional --verify");
        }
        signer.initVerify(store.getCertificate("black"));
        signer.update(Files.readAllBytes(binary));
        if (!signer.verify(Files.readAllBytes(signature)))
            throw new IllegalStateException("Invalid Black runtime signature");
    }
}
