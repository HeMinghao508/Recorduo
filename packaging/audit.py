"""Offline, read-only release review for Python 3.10+. Never prints matched text.
Usage: python -I -B -X utf8 audit.py [--release] directory [directory ...]
TSV: kind, relative file:line (0 for names/binary), numbered roots in argument order.
Exit 0 clean, 1 review findings, 2 incomplete/error. Inspect expanded archives separately.
No symlink/junction traversal. No secrets, raw exceptions or absolute roots in output.
"""
import argparse
import codecs
import hashlib
import os
from pathlib import Path
import re
import stat
import sys

# SHA-256 of the public product feedback address, compared after case folding.
FEEDBACK = "3498a1556f2ba467d20369ec2d2cdc0b6244a06a6ce06a8215f409b730d9bdb5"
PRIVATE = {".local","artifacts","userdata","user data","用户数据","用户资料",".ssh",
           ".aws",".gnupg",".azure",".kube",".idea",".vs","__pycache__",".venv"}
BUILD = {"target","dist","node_modules","out","obj",".cache",".pytest_cache"}
META = {".git",".hg",".svn"}
PRIVATE_FILE = re.compile(
    r"^(?:\.env(?:\..+)?|\.netrc|_netrc|\.git-credentials|\.npmrc|\.pypirc|\.htpasswd|"
    r"id_(?:rsa|ed25519|ecdsa|dsa)(?:_sk)?|(?:oauth|client[_-]?secret|service[_-]?account|"
    r"credentials?|secrets?|private[_-]?keys?)(?:[-_.].*)?|"
    r"(?:preferences|desktop|settings|recent|tokens?|auth)\.json|Cookies|Login Data|"
    r"Recovery(?:-[^.]+)?\.json|.*\.(?:recorduo|miostudio|miopointer|mic\.flac|camera\.mp4|"
    r"p12|pfx|key|pem|jks|kdbx|keystore|ppk|rdp|ovpn|dmp|mdmp|sqlite3?|db))$", re.I)
RELEASE_FILE = re.compile(r"(?:\.(?:pdb|ilk|log|bak|swp|tmp|dump|old|orig|user|suo|pyc)|~)$",re.I)
PUBLIC = re.compile(
    r"(^|/)(?:licenses?|notices?|third[-_ ]?party|vendor|vendored|external|dependencies)(?:/|$)|"
    r"(^|/)(?:.*[-_.])?(?:licen[cs]es?|notices?|copying|copyright|authors|contributors|"
    r"third[-_ ]?party|credits|acknowledg(?:e)?ments?|code_of_conduct)(?:[-_. ].*)?$",re.I)
WIN = r"(?:[A-Za-z]:|/mnt/[A-Za-z])[/\\]+(?:users|用户|使用者|用戶|documents and settings|文档和设置)[/\\]+"
UNIX = r"(?<![A-Za-z0-9])/(?:users|home|var/home|export/home|data/home|home[0-9]+|用户|使用者)/+"
PROFILE = re.compile(r"(?:"+WIN+"|"+UNIX+r")(?P<user>[^\s/\\:\x00<>$%{}\x22\x27*|?]+)",re.I)
ROOT = re.compile(r"(?<![A-Za-z0-9])/(?:var/)?root/(?:\.[\w-]+|[A-Za-z0-9_\u4e00-\u9fff-]+)",re.I)
MASKS = {"public","default","default user","all users","shared","yourname","yourusername",
         "username","your-user","your-user-name","your_name","用户名","你的用户名","使用者名稱",
         "example","example-user","user-profile","...","xxx"}
EMAIL = re.compile(r"(?<![a-z0-9_.+-])[a-z0-9_+.-]{1,64}@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,24}\b",re.I|re.ASCII)
KEYS = re.compile(
    r"-----BEGIN (?:[A-Z0-9 ]{1,36} )?PRIVATE KEY(?: BLOCK)?-----|"
    r"\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{35,}|glpat-[\w-]{16,}|"
    r"(?:AKIA|ASIA)[0-9A-Z]{16}|AIza[\w-]{30,}|(?:sk|rk)_(?:test|live)_[0-9A-Za-z]{16,}|"
    r"sk-(?:proj-|svcacct-)?[0-9A-Za-z_-]{20,}|hf_[A-Za-z0-9]{25,}|"
    r"npm_[A-Za-z0-9]{30,}|xox[baprs]-[\w-]{10,}|ya29\.[\w-]{20,}|"
    r"eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[\w-]{10,}|"
    r"hooks\.slack\.com/services/[\w/-]{15,}|discord(?:app)?\.com/api/webhooks/[\w/-]{15,})",re.ASCII)
ASSIGN = re.compile(
    r"(?i)(?:\b(?:[a-z0-9]+[_-])*(?:api[_-]?key|auth[_-]?token|access[_-]?token|"
    r"refresh[_-]?token|token|pass(?:word|wd)|client[_-]?secret|private[_-]?key|"
    r"accountkey|secret(?:[_-]?(?:access[_-]?)?key)?|authorization)\b|"
    r"密码|密钥|令牌)[\x22\x27]?\s*[:=]\s*[\x22\x27]?(?:(?:basic|bearer)\s+)?"
    r"([A-Za-z0-9+/~_.=-]{8,})")
CREDENTIAL_URL = re.compile(r"(?i)\b[a-z][a-z0-9+.-]{1,15}://[^/\s:@]+:[^\s/@]{4,}@")
DUMMY = re.compile(r"(?i)^(?:x+|none|null|your[-_].*|example.*|placeholder.*|redacted.*|"
                   r"changeme|replace[-_].*|dummy.*|test[-_].*|undefined|process\.env.*|"
                   r"os\.environ.*|std\.env.*|encrypted|password)$")
BIN = {".exe",".dll",".pdb",".lib",".obj",".so",".a",".sys",".wasm",".mp4",".mov",".mp3",
       ".jpg",".jpeg",".png",".bmp",".ico",".gif",".webp",".wav",".pcm",".ttf",".otf",
       ".woff",".woff2",".bin",".deflate",".zip",".7z",".gz",".tgz",".msi",".onnx",".pdf"}
PROFILE_STEMS = ("users","documents and settings","用户","使用者","用戶","文档和设置","/home",
                 "/root/","/var/home","/export/home","/data/home")
TRIGGERS = {s.encode(e).lower() for s in PROFILE_STEMS for e in ("utf-8","gb18030","utf-16le","utf-16be")}
BIN_INTEREST = re.compile(b"|".join(map(re.escape,sorted(TRIGGERS,key=len,reverse=True))))
BIN_KEYS = re.compile(KEYS.pattern.encode(),re.ASCII)
TOKEN_HINT = re.compile(r"BEGIN |gh[pousr]_|github_pat_|glpat-|AKIA|ASIA|AIza|sk[_-]|rk_|hf_|npm_|xox|ya29|eyJ|hooks\.slack|discord")
ASSIGN_HINT = re.compile(r"key|token|secret|pass|authorization|密码|密钥|令牌|://")
PATH_HINT = re.compile(r"users|用户|使用者|用戶|documents and settings|文档和设置|/home|/root/|%2f|\\u002f")
PATH_SEPARATOR = re.compile(r"%(?:2f|5c|3a)|\\u(?:002f|005c|003a)",re.I)
REPARSE = getattr(stat,"FILE_ATTRIBUTE_REPARSE_POINT",0x400)
USERNAME = os.environ.get("USERNAME") or os.environ.get("USER") or ""
CHUNK = 1024 * 1024

def safe_path(name):
    parts = []
    for part in name.split("/"):
        if (EMAIL.search(part) or KEYS.search(part) or ASSIGN.search(part)
                or (USERNAME and USERNAME.casefold() == part.casefold())
                or re.search(r"[A-Za-z0-9_-]{40,}",part)):
            part = "[redacted]"
        parts.append(re.sub(r"[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]","_",part))
    return "/".join(parts)

def has_profile(text):
    if "%" in text or "\\u00" in text:
        text = PATH_SEPARATOR.sub(lambda m: ":" if m[0][-2:].lower()=="3a" else "/", text)
    return any(m["user"].casefold() not in MASKS for m in PROFILE.finditer(text)) or ROOT.search(text)

def private_mail(text):
    for m in EMAIL.finditer(text):
        address=m[0].casefold()
        domain=address.split("@",1)[-1]
        if domain in {"example.com","example.net","example.org"} or domain.endswith((".example",".invalid",".test")):
            continue
        if hashlib.sha256(address.encode()).hexdigest() != FEEDBACK:
            return True
    return False

def credential(line,code):
    for match in ASSIGN.finditer(line):
        value=match[1]
        if DUMMY.fullmatch(value):
            continue
        before=line[match.start(1)-1:match.start(1)]
        if before in {"'",'"'} or re.search(r"(?i)(?:basic|bearer)\s+$",match[0][:-len(value)]):
            return True
        if "?" in line[:match.start()] and line[match.end():].lstrip().startswith(";"):
            continue  # source listings can contain "condition ? token : other.variable;"
        if code and (line[match.end():].lstrip().startswith(("(","::","=",",",";")) or ":" in match[0]):
            continue
        if not code or re.search(r"\d|[+/=~]",value) or re.search(r"(?i)pass(?:word|wd)|密码",match[0]):
            return True
    return bool(CREDENTIAL_URL.search(line))

def encoding_for(header):
    if header.startswith((codecs.BOM_UTF16_LE,codecs.BOM_UTF16_BE)):
        return "utf-16"
    if len(header)>8 and header.count(0)>len(header)//8:
        for side,codec in [(1,"utf-16le"),(0,"utf-16be")]:
            if header[side::2].count(0)>len(header)//4:
                return codec
        return None
    if b"\0" in header:
        return None
    try:
        codecs.getincrementaldecoder("utf-8-sig")().decode(header,False)
        return "utf-8-sig"
    except UnicodeDecodeError:
        return "gb18030"

def embedded_profile(text):
    if has_profile(text):
        return True
    # A counted string in a binary may directly follow a nonzero length byte.
    # A preceding directory separator instead suggests e.g. "src/ui/home/...".
    pos=text.find("/")
    return pos>=0 and "\\" not in text[:pos] and has_profile(text[pos:])

def scan_binary(stream, report, check_mail):
    # Sliding overlap keeps split paths and private-key headers visible, even
    # when an embedded UTF-16 string begins at an odd byte offset.
    tail=b""
    found=set()
    while block:=stream.read(CHUNK):
        data=tail+block
        tail=data[-1024:]
        lower=data.lower()
        if "binary-profile" not in found:
            for m in BIN_INTEREST.finditer(lower):
                start=max(0,m.start()-48)
                sample=data[start:m.end()+256]
                if any(embedded_profile(sample.decode(enc,"replace")) for enc in ("utf-8","gb18030")) or any(
                    embedded_profile(sample[off:].decode(enc,"replace"))
                    for off in (0,1) for enc in ("utf-16le","utf-16be")):
                    found.add("binary-profile")
                    break
        if "binary-key" not in found and BIN_KEYS.search(data.replace(b"\0",b"")):
            found.add("binary-key")
        if check_mail and "binary-email" not in found:
            flat=data.replace(b"\0",b"")
            for m in re.finditer(rb"@[A-Za-z0-9-]{1,64}\.[A-Za-z]{2,24}\b",flat):
                if private_mail(flat[max(m.start()-64,0):m.end()].decode("ascii","replace")):
                    found.add("binary-email")
                    break
    for label in sorted(found):
        report(label,0)

def scan_file(path, relative, report):
    public=PUBLIC.search(relative)
    with path.open("rb") as stream:
        head=stream.read(8192)
        stream.seek(0)
        enc=encoding_for(head)
        if head.startswith(b"MZ") or path.suffix.lower() in BIN or not enc:
            scan_binary(stream,report,not public and path.name.casefold()=="recorduo.exe")
            return
        import io
        code=path.suffix.lower() in {".c",".cc",".cpp",".h",".cs",".rs",".go",".ts",".js",".py",".ps1"}
        with io.TextIOWrapper(stream,encoding=enc,errors="replace") as text:
            for n,line in enumerate(text,1):
                lower=line.lower()
                if PATH_HINT.search(lower) and has_profile(line):
                    report("local-profile",n)
                if TOKEN_HINT.search(line) and KEYS.search(line):
                    report("secret-pattern",n)
                if (":" in line or "=" in line) and ASSIGN_HINT.search(lower) and credential(line,code):
                    report("credential",n)
                if not public and "@" in line and private_mail(line):
                    report("email-review",n)

def audit(root, prefix, release):
    findings=0
    failed=False
    def emit(kind,rel,line=0):
        nonlocal findings,failed
        findings+=1
        failed |= kind in {"unreadable","linked-entry","unsupported-entry","invalid-root"}
        print(f"{kind}\t{prefix}{safe_path(rel)}:{line}",flush=True)
    try:
        st=root.lstat()
        if not stat.S_ISDIR(st.st_mode) or getattr(st,"st_file_attributes",0)&REPARSE:
            emit("invalid-root",".")
            return 2
    except OSError:
        emit("invalid-root",".")
        return 2
    stack=[root]
    while stack:
        directory=stack.pop()
        try:
            entries=sorted(directory.iterdir(),key=lambda p:p.name.casefold())
        except OSError:
            emit("unreadable",directory.relative_to(root).as_posix())
            continue
        for path in entries:
            rel=path.relative_to(root).as_posix()
            name=path.name.casefold()
            try:
                st=path.lstat()
                if name in META:
                    if release: emit("repository-metadata",rel)
                    continue
                if stat.S_ISLNK(st.st_mode) or getattr(st,"st_file_attributes",0)&REPARSE:
                    emit("linked-entry",rel)
                    continue
                if stat.S_ISDIR(st.st_mode):
                    if name in PRIVATE or name in BUILD:
                        if release: emit("excluded-directory",rel)
                        continue
                    if name=="program" and not release:
                        continue
                    stack.append(path)
                elif stat.S_ISREG(st.st_mode):
                    if (PRIVATE_FILE.fullmatch(name) and name not in {".env.example",".env.sample",".env.template"}
                            or release and RELEASE_FILE.search(name) and name!="cargo.toml.orig"):
                        emit("sensitive-filename",rel)
                    scan_file(path,root.name+"/"+rel,lambda kind,n:emit(kind,rel,n))
                else:
                    emit("unsupported-entry",rel)
            except (OSError,UnicodeError,ValueError,OverflowError):
                emit("unreadable",rel)
    return 2 if failed else int(findings>0)

if __name__=="__main__":
    sys.stdout.reconfigure(encoding="utf-8",errors="backslashreplace")
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release",action="store_true")
    parser.add_argument("roots",nargs="+",type=Path)
    args=parser.parse_args()
    sys.exit(max(audit(root,f"[{i}]/" if len(args.roots)>1 else "",args.release)
                 for i,root in enumerate(args.roots,1)))
