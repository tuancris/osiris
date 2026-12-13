import com.microsoft.java.debug.core.*;
import com.microsoft.java.debug.core.adapter.*;
import com.microsoft.java.debug.core.protocol.Types;
import com.sun.jdi.*;
import java.io.File;
import java.net.URI;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.CompletableFuture;
import java.util.function.Consumer;
import java.util.regex.*;
import javax.tools.ToolProvider;

// Osiris's Java debug adapter: Microsoft's java-debug core over stdio, without a language server.
//   OSIRIS_JAVA_SOURCE + OSIRIS_JAVA_CLASSES  compile that one file (with -g) into CLASSES first
//   OSIRIS_JAVA_CLASSPATH                     project classpath (compiling against it, too)
//   OSIRIS_JAVA_SOURCEPATH                    source roots used to map classes back to files
public final class OsirisJava implements ISourceLookUpProvider, IEvaluationProvider,
        IHotCodeReplaceProvider, ICompletionsProvider, IVirtualMachineManagerProvider {
    final List<Path> roots;
    final Path single;

    OsirisJava(List<Path> roots, Path single) {
        this.roots = roots;
        this.single = single;
    }

    public static void main(String[] args) throws Exception {
        List<Path> roots = new ArrayList<>();
        String sp = System.getenv("OSIRIS_JAVA_SOURCEPATH");
        if (sp != null) for (String s : sp.split(File.pathSeparator)) if (!s.isBlank()) roots.add(Path.of(s));
        String src = System.getenv("OSIRIS_JAVA_SOURCE"), classes = System.getenv("OSIRIS_JAVA_CLASSES");
        Path single = null;
        if (src != null && classes != null) {
            single = Path.of(src);
            Path out = Files.createDirectories(Path.of(classes));
            Runtime.getRuntime().addShutdownHook(new Thread(() -> {
                try (var paths = Files.walk(out)) {
                    for (var p : paths.sorted(Comparator.reverseOrder()).toList()) Files.deleteIfExists(p);
                } catch (Exception e) { System.err.println(e); }
            }));
            Path root = rootOf(single);
            if (!roots.contains(root)) roots.add(0, root);
            List<String> javac = new ArrayList<>(List.of("-proc:none", "-encoding", "UTF-8", "-g", "-d", out.toString()));
            String cp = System.getenv("OSIRIS_JAVA_CLASSPATH");
            if (cp != null && !cp.isBlank()) { javac.add("-cp"); javac.add(cp); }
            // Classes the file uses from the same source tree are compiled along with it.
            javac.add("-sourcepath");
            javac.add(String.join(File.pathSeparator, roots.stream().map(Path::toString).toList()));
            javac.add(single.toString());
            int status = ToolProvider.getSystemJavaCompiler().run(null, System.err, System.err, javac.toArray(String[]::new));
            if (status != 0) throw new IllegalArgumentException("Compilation of " + single + " failed");
        }
        var bridge = new OsirisJava(roots, single);
        var providers = new ProviderContext();
        providers.registerProvider(ISourceLookUpProvider.class, bridge);
        providers.registerProvider(IEvaluationProvider.class, bridge);
        providers.registerProvider(IHotCodeReplaceProvider.class, bridge);
        providers.registerProvider(ICompletionsProvider.class, bridge);
        providers.registerProvider(IVirtualMachineManagerProvider.class, bridge);
        new ProtocolServer(System.in, System.out, providers).run();
        System.exit(0);
    }

    static final Pattern PACKAGE = Pattern.compile("^\\s*package\\s+([\\w.]+)\\s*;", Pattern.MULTILINE);

    static String packageOf(Path file) {
        try {
            String text = Files.readString(file).replaceAll("(?s)/\\*.*?\\*/", "").replaceAll("//[^\\n]*", "");
            Matcher m = PACKAGE.matcher(text);
            return m.find() ? m.group(1) : "";
        } catch (Exception e) { return ""; }
    }

    static Path rootOf(Path file) {
        String pkg = packageOf(file);
        Path dir = file.toAbsolutePath().getParent();
        if (!pkg.isEmpty()) for (int i = pkg.split("\\.").length; i > 0 && dir.getParent() != null; i--) dir = dir.getParent();
        return dir;
    }

    static Path toPath(String uri) {
        try { return Paths.get(new URI(uri)); } catch (Exception e) { return Path.of(uri); }
    }

    public VirtualMachineManager getVirtualMachineManager() { return Bootstrap.virtualMachineManager(); }
    public boolean supportsRealtimeBreakpointVerification() { return false; }

    public String[] getFullyQualifiedName(String uri, int[] lines, int[] cols) {
        Path file = toPath(uri);
        String stem = file.getFileName().toString().replaceFirst("\\.java$", "");
        String pkg = packageOf(file);
        var names = new String[lines.length];
        Arrays.fill(names, pkg.isEmpty() ? stem : pkg + "." + stem);
        return names;
    }

    public JavaBreakpointLocation[] getBreakpointLocations(String uri, Types.SourceBreakpoint[] bps) {
        int[] lines = Arrays.stream(bps).mapToInt(b -> b.line).toArray();
        String[] names = getFullyQualifiedName(uri, lines, new int[lines.length]);
        var out = new JavaBreakpointLocation[bps.length];
        for (int i = 0; i < bps.length; i++) {
            out[i] = new JavaBreakpointLocation(bps[i].line, bps[i].column);
            out[i].setClassName(names[i]);
        }
        return out;
    }

    public String getSourceFileURI(String cls, String path) {
        if (path != null) {
            for (Path root : roots) {
                Path f = root.resolve(path);
                if (Files.isRegularFile(f)) return f.toUri().toString();
            }
        }
        if (single != null) {
            String top = cls.replaceFirst("\\$.*", "");
            String pkg = packageOf(single), stem = single.getFileName().toString().replaceFirst("\\.java$", "");
            if (top.equals(pkg.isEmpty() ? stem : pkg + "." + stem)) return single.toUri().toString();
        }
        return null;
    }

    public String getSourceContents(String uri) {
        try { return Files.readString(toPath(uri)); } catch (Exception e) { return null; }
    }

    public List<MethodInvocation> findMethodInvocations(String uri, int line) { return List.of(); }
    public boolean isInEvaluation(ThreadReference t) { return false; }

    // Watches and the console: `name`, `this`, a field of `this` (or a static of the frame's class),
    // then `.field` / `.length` steps, e.g. `order.customer.name`, `items.length`.
    public CompletableFuture<Value> evaluate(String expr, ThreadReference thread, int depth) {
        try {
            StackFrame frame = thread.frame(depth);
            String[] parts = expr.trim().split("\\s*\\.\\s*");
            Value v;
            String head = parts[0];
            if (head.equals("this")) {
                v = frame.thisObject();
            } else {
                LocalVariable local = null;
                try { local = frame.visibleVariableByName(head); } catch (AbsentInformationException ignored) {}
                if (local != null) {
                    v = frame.getValue(local);
                } else {
                    ObjectReference self = frame.thisObject();
                    ReferenceType type = self != null ? self.referenceType() : frame.location().declaringType();
                    Field f = type.fieldByName(head);
                    if (f == null) throw new IllegalArgumentException("Cannot find local variable or field '" + head + "'");
                    v = f.isStatic() ? f.declaringType().getValue(f) : self.getValue(f);
                }
            }
            for (int i = 1; i < parts.length; i++) {
                if (v instanceof ArrayReference a && parts[i].equals("length")) {
                    v = thread.virtualMachine().mirrorOf(a.length());
                } else if (v instanceof ObjectReference o) {
                    Field f = o.referenceType().fieldByName(parts[i]);
                    if (f == null) throw new IllegalArgumentException("No field '" + parts[i] + "' in " + o.referenceType().name());
                    v = o.getValue(f);
                } else {
                    throw new IllegalArgumentException("Cannot read '" + parts[i] + "' of " + (v == null ? "null" : v.type().name()));
                }
            }
            return CompletableFuture.completedFuture(v);
        } catch (Exception e) { return CompletableFuture.failedFuture(e); }
    }

    public CompletableFuture<Value> evaluate(String expr, ObjectReference obj, ThreadReference t) {
        return evaluate(expr, t, 0);
    }
    public CompletableFuture<Value> evaluateForBreakpoint(IEvaluatableBreakpoint bp, ThreadReference t) {
        return CompletableFuture.failedFuture(new UnsupportedOperationException("Conditional breakpoints need a language server"));
    }
    public CompletableFuture<Value> invokeMethod(ObjectReference obj, String method, String sig,
            Value[] args, ThreadReference t, boolean parent) {
        return CompletableFuture.failedFuture(new UnsupportedOperationException());
    }
    public void clearState(ThreadReference t) {}
    public void onClassRedefined(Consumer<List<String>> c) {}
    public CompletableFuture<List<String>> redefineClasses() {
        return CompletableFuture.failedFuture(new UnsupportedOperationException());
    }
    public io.reactivex.Observable<HotCodeReplaceEvent> getEventHub() { return io.reactivex.Observable.empty(); }
    public List<Types.CompletionItem> codeComplete(StackFrame frame, String snippet, int line, int col) {
        return List.of();
    }
}
