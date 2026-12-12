"""matplotlib backend of Osiris's Plots tool window (MPLBACKEND=module://osiris_matplotlib_backend).

plt.show() saves every open figure as a PNG in OSIRIS_PLOTS_DIR, where the IDE picks it up, and
closes the figures; Figure.show() saves that figure. A figure shown again unchanged is not saved twice.
"""

import hashlib
import io
import itertools
import os
import time
import weakref

from matplotlib._pylab_helpers import Gcf
from matplotlib.backend_bases import FigureManagerBase, _Backend
from matplotlib.backends.backend_agg import FigureCanvasAgg

_counter = itertools.count()
# The digest of each live figure's last saved image.
_saved = weakref.WeakKeyDictionary()


def _save(figure):
    directory = os.environ.get("OSIRIS_PLOTS_DIR")
    if not directory:
        return
    buffer = io.BytesIO()
    figure.savefig(buffer, format="png")
    data = buffer.getvalue()
    digest = hashlib.sha1(data).digest()
    if _saved.get(figure) == digest:
        return
    os.makedirs(directory, exist_ok=True)
    name = "%d-%d-%d.png" % (time.time_ns(), os.getpid(), next(_counter))
    # Written under a hidden name first: the IDE reads only finished files.
    partial = os.path.join(directory, "." + name)
    with open(partial, "wb") as file:
        file.write(data)
    os.replace(partial, os.path.join(directory, name))
    _saved[figure] = digest


class FigureManagerOsiris(FigureManagerBase):
    def show(self):
        _save(self.canvas.figure)


class FigureCanvasOsiris(FigureCanvasAgg):
    manager_class = FigureManagerOsiris


@_Backend.export
class _BackendOsiris(_Backend):
    FigureCanvas = FigureCanvasOsiris
    FigureManager = FigureManagerOsiris

    @staticmethod
    def show(*args, **kwargs):
        for manager in Gcf.get_all_fig_managers():
            _save(manager.canvas.figure)
        Gcf.destroy_all()
