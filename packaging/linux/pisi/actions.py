import os
import shutil

from pisi.actionsapi import get, pisitools

WorkDir = "featherplay"
NoStrip = ["/usr/bin/featherplay"]


def install():
    pisitools.dobin("featherplay")
    share = os.path.join(get.installDIR(), "usr/share")
    shutil.copytree("share", share)
    pisitools.dodoc("LICENSE", "THIRD_PARTY.md")
    pisitools.dodir("/usr/share/featherplay")
    with open(os.path.join(share, "featherplay/package"), "w") as marker:
        marker.write("pisi\n")
