# Usage: python build.py NEW_DIRECTORY (requires JDK 21 on PATH).
import hashlib
from pathlib import Path
import subprocess
import sys
import urllib.request

DEPENDENCIES = {
    "com/microsoft/java/com.microsoft.java.debug.core/0.53.1/com.microsoft.java.debug.core-0.53.1":
        "50c58683cc97e91e95d73a6160df0316f3a1832045d33e7ea93fdf852a65fb38",
    "commons-io/commons-io/2.14.0/commons-io-2.14.0":
        "e35d1df7232568ed4b81d9a9ed94a0159b3ff6cf1915cc21eef5cb55d7b157a2",
    "org/apache/commons/commons-lang3/3.6/commons-lang3-3.6":
        "89c27f03fff18d0b06e7afd7ef25e209766df95b6c1269d6c3ebbdea48d5f284",
    "com/google/code/gson/gson/2.8.9/gson-2.8.9":
        "d3999291855de495c94c743761b8ab5176cfeabe281a5ab0d8e8d45326fd703e",
    "org/reactivestreams/reactive-streams/1.0.4/reactive-streams-1.0.4":
        "f75ca597789b3dac58f61857b9ac2e1034a68fa672db35055a8fb4509e325f28",
    "io/reactivex/rxjava2/rxjava/2.2.21/rxjava-2.2.21":
        "59df6541a840018f0f4c899aae4f4c1f4383f4c16feb5268615fbe384d28501c",
}

def build(dest):
    dest.mkdir(parents=True, exist_ok=False)
    for key, digest in DEPENDENCIES.items():
        with urllib.request.urlopen(f"https://repo.maven.apache.org/maven2/{key}.jar", timeout=45) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"Invalid checksum for {key}")
        (dest / (key.split("/")[-1] + ".jar")).write_bytes(data)
    source = Path(__file__).with_name("OsirisJava.java")
    subprocess.run(["javac", "-cp", str(dest / "*"), "-d", str(dest), str(source)], check=True)
    print(f"OSIRIS_JAVA_DEBUG={dest}")

if __name__ == "__main__":
    build(Path(sys.argv[1]).resolve())
