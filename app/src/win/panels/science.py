"""On-demand bridge to packages in the project's Python interpreter."""
import json, os, sys, runpy

mode, path = sys.argv[1:3]
sys.argv = [path]

def execute():
    sys.path.insert(0, os.path.dirname(os.path.abspath(path)))
    runpy.run_path(path, run_name="__main__")

def emit(*cells):
    print("OSIRIS_ROW " + json.dumps(list(map(str, cells))))

if mode == "coverage":
    import coverage
    cov = coverage.Coverage(data_file=None, config_file=False)
    cov.start()
    try:
        execute()
    finally:
        cov.stop()
    for src in sorted(cov.get_data().measured_files()):
        if os.path.abspath(src).startswith(os.getcwd() + os.sep) or os.path.abspath(src) == os.path.abspath(path):
            _, statements, _, missing, _ = cov.analysis2(src)
            total = len(statements)
            emit(os.path.relpath(src), f"{100 - 100*len(missing)/max(1,total):.1f}%", total, len(missing))
elif mode == "sample":
    import threading
    main = threading.get_ident()
    target = os.path.normcase(os.path.abspath(path))
    done = threading.Event()
    stacks = {}
    def sample():
        while not done.wait(0.01):
            frame = sys._current_frames().get(main)
            stack = []
            while frame and len(stack) < 128:
                code = frame.f_code
                stack.append((code.co_name, code.co_filename, code.co_firstlineno))
                if os.path.normcase(os.path.abspath(code.co_filename)) == target and code.co_name == "<module>":
                    key = tuple(reversed(stack))
                    if len(stacks) < 1500 or key in stacks:
                        stacks[key] = stacks.get(key, 0) + 1
                    break
                frame = frame.f_back
            del frame
    worker = threading.Thread(target=sample, daemon=True)
    worker.start()
    try:
        execute()
    finally:
        done.set()
        worker.join()
        for key, count in stacks.items():
            print("OSIRIS_STACK " + json.dumps([count, key]))
        if not stacks:
            print("No samples captured. Use Profile for short scripts.")
elif mode in ("profile", "snapshot"):
    import pstats
    if mode == "snapshot":
        stats = pstats.Stats(path).stats
    else:
        import cProfile
        profiler = cProfile.Profile()
        profiler.runcall(execute)
        stats = pstats.Stats(profiler).stats
    for (src,line,name), (_,calls,own,total,_) in sorted(stats.items(), key=lambda pair:-pair[1][3])[:1000]:
        emit(name, calls, f"{own*1000:.3f}", f"{total*1000:.3f}", f"{src}:{line}")
elif mode == "plots":
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    from PIL import Image
    execute()
    for num in plt.get_fignums()[:8]:
        canvas = plt.figure(num).canvas
        canvas.draw()
        im = Image.frombytes("RGBA", canvas.get_width_height(), canvas.buffer_rgba().tobytes())
        im.thumbnail((900,700))
        print("OSIRIS_PLOT", im.width, im.height, im.tobytes("raw", "BGRA").hex())
    if not plt.get_fignums():
        print("No open matplotlib figures")
elif mode == "variables":
    import ast
    from jupyter_client import BlockingKernelClient
    from jupyter_core.paths import jupyter_runtime_dir
    from pathlib import Path
    p = Path(path)
    if not p.is_absolute():
        p = Path(jupyter_runtime_dir()) / p
    if not p.is_file():
        raise ValueError("Enter a running local kernel's connection JSON path")
    client = BlockingKernelClient(connection_file=str(p))
    client.load_connection_file()
    if client.transport != "tcp" or client.ip not in ("127.0.0.1", "::1", "localhost"):
        raise ValueError("Only local kernels are supported")
    client.start_channels()
    try:
        client.wait_for_ready(timeout=6)
        expr = "[(k,type(v).__name__,repr(v)[:240]) for k,v in list(globals().items()) if not k.startswith('_') and k not in ('In','Out','get_ipython','exit','quit','open')][:1000]"
        reply = client.execute("", silent=True, store_history=False, user_expressions={"vars":expr}, reply=True, timeout=8)
        result = reply["content"]["user_expressions"]["vars"]
        if result["status"] != "ok":
            raise RuntimeError(result["evalue"])
        for row in ast.literal_eval(result["data"]["text/plain"]):
            emit(*row)
    finally:
        client.stop_channels()
