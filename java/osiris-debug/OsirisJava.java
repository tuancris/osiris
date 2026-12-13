import com.microsoft.java.debug.core.*;
import com.microsoft.java.debug.core.adapter.*;
import com.microsoft.java.debug.core.protocol.Types;
import com.sun.jdi.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.CompletableFuture;
import java.util.function.Consumer;
import javax.tools.ToolProvider;

// Optional JDK adapter for a single default-package source file.
public final class OsirisJava implements ISourceLookUpProvider, IEvaluationProvider,
        IHotCodeReplaceProvider, ICompletionsProvider, IVirtualMachineManagerProvider {
    final Path source;
    final String name;
    OsirisJava(Path file) {
        source = file;
        name = file.getFileName().toString().replaceFirst("\\.java$", "");
    }

    public static void main(String[] args) throws Exception {
        var bridge = new OsirisJava(Path.of(System.getenv("OSIRIS_JAVA_SOURCE")));
        Path out = Files.createDirectory(Path.of(System.getenv("OSIRIS_JAVA_CLASSES")));
        Runtime.getRuntime().addShutdownHook(new Thread(() -> {
            try (var paths = Files.walk(out)) {
                for (var p : paths.sorted(Comparator.reverseOrder()).toList()) Files.deleteIfExists(p);
            } catch (Exception e) { System.err.println(e); }
        }));
        int status = ToolProvider.getSystemJavaCompiler().run(null, System.err, System.err,
            "-proc:none", "-encoding", "UTF-8", "-g", "-d", out.toString(), bridge.source.toString());
        if (status != 0 || !Files.exists(out.resolve(bridge.name + ".class")))
            throw new IllegalArgumentException("Expected a default-package Java main class matching the filename");
        var providers = new ProviderContext();
        providers.registerProvider(ISourceLookUpProvider.class, bridge);
        providers.registerProvider(IEvaluationProvider.class, bridge);
        providers.registerProvider(IHotCodeReplaceProvider.class, bridge);
        providers.registerProvider(ICompletionsProvider.class, bridge);
        providers.registerProvider(IVirtualMachineManagerProvider.class, bridge);
        new ProtocolServer(System.in, System.out, providers).run();
        System.exit(0);
    }
    public VirtualMachineManager getVirtualMachineManager() { return Bootstrap.virtualMachineManager(); }
    public boolean supportsRealtimeBreakpointVerification() { return false; }
    public String[] getFullyQualifiedName(String uri, int[] lines, int[] cols) {
        var names = new String[lines.length];
        Arrays.fill(names, name);
        return names;
    }
    public JavaBreakpointLocation[] getBreakpointLocations(String uri, Types.SourceBreakpoint[] bps) {
        return Arrays.stream(bps).map(bp -> {
            var loc = new JavaBreakpointLocation(bp.line, bp.column);
            loc.setClassName(name);
            return loc;
        }).toArray(JavaBreakpointLocation[]::new);
    }
    public String getSourceFileURI(String cls, String path) {
        return cls.equals(name) || cls.startsWith(name + "$") ? source.toUri().toString() : null;
    }
    public String getSourceContents(String uri) { return null; }
    public List<MethodInvocation> findMethodInvocations(String uri, int line) { return List.of(); }
    public boolean isInEvaluation(ThreadReference t) { return false; }
    public CompletableFuture<Value> evaluate(String expr, ThreadReference thread, int depth) {
        try {
            var frame = thread.frame(depth);
            var local = frame.visibleVariableByName(expr.trim());
            if (local == null) throw new IllegalArgumentException("Watch supports local names only");
            return CompletableFuture.completedFuture(frame.getValue(local));
        } catch (Exception e) { return CompletableFuture.failedFuture(e); }
    }
    public CompletableFuture<Value> evaluate(String expr, ObjectReference obj, ThreadReference t) {
        return evaluate(expr, t, 0);
    }
    public CompletableFuture<Value> evaluateForBreakpoint(IEvaluatableBreakpoint bp, ThreadReference t) {
        return CompletableFuture.failedFuture(new UnsupportedOperationException());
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
