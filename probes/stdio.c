#include <stdint.h>
#include <stdio.h>
#include <io.h>
#include <fcntl.h>
#include <share.h>
#include <sys/stat.h>

static char buf[32];

uint64_t entry(void) {
    const wchar_t *path=L"..\\Content\\lines.txt";
    FILE *f=_wfsopen(path,L"rt",_SH_DENYNO);
    if(!f)return 1;
    int fd=_fileno(f);
    if(fd<3 || _isatty(fd) || _isatty(1))return 2;
    if(getc(f)!='A'||!fgets(buf,sizeof(buf),f)||buf[0]!='B'||buf[1]!='\n'||buf[2]!=0)return 3;
    if(!fgets(buf,sizeof(buf),f)||buf[0]!='C'||buf[1]!='\n'||buf[2]!=0)return 4;
    if(getc(f)!=EOF||!feof(f)||ferror(f))return 5;
    rewind(f);
    if(feof(f)||getc(f)!='A')return 6;
    if(fclose(f))return 7;
    if(_wfopen_s(&f,path,L"rb")||!f)return 8;
    if(fread(buf,1,4,f)!=4||buf[0]!='A'||buf[2]!='\r'||buf[3]!='\n')return 9;
    if(fclose(f))return 10;
    fd=_open("../CONTENT/lines.txt",_O_RDONLY|_O_BINARY);
    if(fd<3 || _lseeki64(fd,-3,SEEK_END)!=4 || _read(fd,buf,3)!=3 || buf[0]!='C')return 11;
    if(_lseeki64(fd,INT64_C(0x10000000a),SEEK_SET)!=INT64_C(0x10000000a))return 12;
    if(_read(fd,buf,1)!=0 || _close(fd) || _read(fd,buf,1)!=-1)return 13;
    if(_open("..\\Content\\lines.txt",_O_WRONLY|_O_TRUNC)!=-1)return 14;
    if(_wfopen_s(&f,L"../Content/test.log",L"wt+")||!f)return 15;
    if(fputs("Probe",f)<0 || fputc('\n',f)!='\n' || ftell(f)!=7)return 16;
    rewind(f);
    if(!fgets(buf,7,f)||buf[5]!='\n'||buf[6]!=0)return 17;
    if(fclose(f))return 18;
    fd=_open("../content/test.log",_O_RDWR|_O_APPEND|_O_BINARY);
    if(fd<3 || _write(fd,"42",2)!=2 || _lseeki64(fd,0,SEEK_SET)!=0)return 19;
    if(_read(fd,buf,10)!=9 || buf[5]!='\r' || buf[7]!='4' || buf[8]!='2')return 20;
    if(_close(fd))return 21;
    struct _stat64 st;
    if(_stat64("../content/test.log",&st) || st.st_size!=9)return 22;
    if(_open("../content/test.log",_O_CREAT|_O_EXCL|_O_WRONLY,0600)!=-1)return 23;
#ifdef READ_BENCH
    f=fopen("../Content/bytes.bin","rb");
    if(!f)return 24;
    unsigned sum=0;
    for(unsigned i=0;i<32768;i++)sum+=getc(f);
    if(sum!=32768u*42u || getc(f)!=EOF || !feof(f) || fclose(f))return 25;
#endif
    return 42;
}
