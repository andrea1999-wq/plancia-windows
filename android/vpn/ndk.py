# Tira fuori dal pacchetto NDK di Google solo quello che serve per compilare per arm64. Uso: python3 -I ndk.py archivio.zip cartella
import zipfile,sys,re,os,stat
z=zipfile.ZipFile(sys.argv[1]); out=sys.argv[2]; P=r'android-ndk-r30/toolchains/llvm/prebuilt/linux-x86_64/'
keep=re.compile(P+r'(bin/(clang(-\d+)?|clang\+\+|ld\.lld|ld64\.lld|lld|llvm-(ar|ranlib|strip|readelf|readobj|objcopy|nm)|aarch64-linux-android26-clang)$|sysroot/usr/include/|sysroot/usr/lib/aarch64-linux-android/([^/]+$|26/)|lib/clang/[^/]+/(include/|lib/linux/(libclang_rt\.builtins-aarch64|aarch64/))|lib/lib[^/]*\.so[^/]*$|lib/x86_64-unknown-linux-gnu/lib[^/]*\.so)')
n=0
for i in z.infolist():
    if not keep.match(i.filename) or i.filename.endswith('/') or '..' in i.filename: continue
    d=os.path.join(out,i.filename.split('linux-x86_64/',1)[1]); os.makedirs(os.path.dirname(d),exist_ok=True); m=i.external_attr>>16
    if stat.S_ISLNK(m): os.symlink(z.read(i).decode(),d)
    else:
        with z.open(i) as a, open(d,'wb') as b:
            while (c:=a.read(1<<20)): b.write(c)
        os.chmod(d,m&0o777 or 0o644)
    n+=1
print(n)
