"""Whether Ombi learns that something is there, set up by its adapter and nothing else."""
import os,sys,http.server,threading,pathlib
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import lab
DATA=pathlib.Path('/tmp/arrived'); OMBI='ghcr.io/lemonfiber/ombi@sha256:d7a4022735e4cde98df4e24c87903654cb9df999cf6ca92a8de790156771c04f'
def up(name,image,port,*env):
    more=['-v',f'{DATA}:/data'] if name!='msvc-ombi' else ['-v','/tmp/ombi-config:/config','--add-host','host.docker.internal:host-gateway']
    lab.sh('docker','rm','-fv',name,ok=False); lab.sh('docker','run','-d','--name',name,'--network',lab.NET,'--memory','1500m',*[x for e in env for x in('-e',e)],*more,'-p',f'127.0.0.1::{port}',image); return lab.at(name,port)
lab.up=up
from lab import *
BAD=[]; TOLD=[]; CONF=pathlib.Path('/tmp/adapter'); AK='probe-adapter-key'; AT='http://127.0.0.1:18080'
def held(what,ok,why=''):
    print(('HELD  ' if ok else 'BROKEN'),what,'' if ok else why,flush=True)
    if not ok: BAD.append(what)
class Hook(http.server.BaseHTTPRequestHandler):
    def log_message(self,*a): pass
    def do_POST(self):
        b=self.rfile.read(int(self.headers.get('Content-Length') or 0)).decode(); TOLD.append((time.time(),b)); self.send_response(200); self.send_header('Content-Length','0'); self.end_headers()
threading.Thread(target=http.server.ThreadingHTTPServer(('0.0.0.0',18099),Hook).serve_forever,daemon=True).start()
def film(folder,file,nfo=None):
    d=DATA/folder; d.mkdir(parents=True,exist_ok=True)
    sh('ffmpeg','-loglevel','error','-y','-f','lavfi','-i','testsrc=duration=150:size=640x360:rate=5','-f','lavfi','-i','anullsrc=r=22050:cl=mono','-shortest','-c:v','libx264','-preset','ultrafast','-c:a','aac',str(d/file))
    if nfo: (d/nfo[0]).write_text(nfo[1])
def nfo(kind,title,tmdb,tvdb=None): return ('movie.nfo' if kind=='movie' else 'tvshow.nfo',f'<{kind}><title>{title}</title><tmdbid>{tmdb}</tmdbid><uniqueid type="tmdb" default="true">{tmdb}</uniqueid>'+(f'<uniqueid type="tvdb">{tvdb}</uniqueid>' if tvdb else '')+f'</{kind}>')
def until(n,ok,every=5):
    t=time.time()
    while time.time()-t<n:
        if ok(): return round(time.time()-t)
        time.sleep(every)
sh('docker','network','create',NET,ok=False); film('movies/The Matrix (1999)','The Matrix (1999).mkv',nfo('movie','The Matrix',603)); film('tv/Game of Thrones/Season 01','Game of Thrones S01E01.mkv',None); (DATA/'tv/Game of Thrones/tvshow.nfo').write_text(nfo('tvshow','Game of Thrones',1399,121361)[1]); sh('chmod','-R','a+rwX',str(DATA))
m=media('jellyfin')
for name,kind,path in(('Films','movies','movies'),('Series','tvshows','tv')): print('library',name,call(m['base'],'POST',f'/Library/VirtualFolders?name={name}&collectionType={kind}&paths=%2Fdata%2F{path}&refreshLibrary=true',{'LibraryOptions':{}},Authorization=m['auth'])[0])
def items():
    r=call(m['base'],'GET','/Items?Recursive=true&IncludeItemTypes=Movie,Series,Episode&Fields=ProviderIds&api_key='+m['key'])[1]; return [(i['Name'],i['Type'],i.get('ProviderIds')) for i in r.get('Items',[])] if isinstance(r,dict) else []
until(180,lambda:len(items())>=3 and all(x[2] for x in items()),2); print('the media server holds',items())
c=pathlib.Path('/tmp/ombi-config'); c.mkdir(exist_ok=True); c.chmod(0o777)
b=up('msvc-ombi',OMBI,5000)
try: wait(b,'/api/v1/Status')
except SystemExit: print(sh('docker','ps','-a')); print(subprocess.run(['docker','logs','msvc-ombi'],capture_output=True,text=True)); raise
print('Ombi is up',call(b,'GET','/api/v1/Status/info'))
CONF.mkdir(exist_ok=True); (CONF/'lemonfiber.key').write_text(AK); (CONF/'upstream.json').write_text(json.dumps({'api_key':KEY}))
a=subprocess.Popen(['target/release/ombi-adapter','--listen','127.0.0.1:18080','--upstream',b,'--configuration',str(CONF)]); until(30,lambda:call(AT,'GET','/lemonfiber/adapter/v1/about',Authorization=f'Bearer {AK}')[0]==200,1)
def ask(op,**body): return call(AT,'POST',f'/lemonfiber/request.intake/v1/{op}',body,Authorization=f'Bearer {AK}')
def source(**cred): return dict(at='http://msvc-jf:8096',protocol='jellyfin',credential=cred,members_sign_in=True)
r=ask('establish',source=source(**{'user-pass':dict(username='operator',password=PW)})); held('the owner is made',r[0] in(200,204),str(r))
r=ask('configure_identity',source=source(**{'api-key':m['key']})); held('the setup is finished',r[0] in(200,204),str(r)); print('members',ask('link_members',members=[m['ana']]))
def O(me,p,body=None,**h): return call(b,me,'/api'+p,body,ApiKey=KEY,**h)
print('jellyfin in Ombi',str({k:v for s in O('GET','/v1/Settings/jellyfin')[1].get('servers',[]) for k,v in s.items() if k!='apiKey'})[:400]); print('its schedule',{k:v for k,v in O('GET','/v1/Settings/jobs')[1].items() if 'ellyfin' in k})
print('hook',O('POST','/v1/Settings/notifications/webhook',{'enabled':True,'webhookUrl':'http://host.docker.internal:18099/','applicationToken':''}))
def movie(i): return (O('GET',f'/v2/Search/Movie/{i}')[1] or {})
def show(i): return (O('GET',f'/v2/Search/Tv/moviedb/{i}')[1] or {})
def there(x): return {k:x.get(k) for k in('available','fullyAvailable','partlyAvailable','requested','approved')} if isinstance(x,dict) else str(x)[:200]
def of(x,k): return isinstance(x,dict) and bool(x.get(k))
print('before any scan',there(movie(603)),there(show(1399)))
print('=== WHAT WAS THERE BEFORE'); n=len(TOLD); print('content scan',O('POST','/v1/Job/jellyfincontentcacher')[0])
t=until(240,lambda:of(movie(603),'available')); held('a film from before is there in Ombi, nothing switched on by hand',t is not None,str(there(movie(603)))); print('after',t)
t=until(240,lambda:of(show(1399),'available') or of(show(1399),'partlyAvailable')); held('and a series, as far as it is',t is not None,str(there(show(1399)))); print('after',t,there(show(1399))); time.sleep(5); held('and nobody was told',len(TOLD)==n,str(TOLD[n:])[:400])
print('=== WHAT ARRIVES'); s,tok=call(b,'POST','/api/v1/Token',{'username':'ana','password':m['pw'],'rememberMe':False,'usePlexAdminAccount':False,'usePlexOAuth':False}); print('ana signs in',s); H='Bearer '+(tok.get('access_token','') if isinstance(tok,dict) else '')
r=call(b,'POST','/api/v1/Request/movie',{'theMovieDbId':604,'languageCode':'en','is4kRequest':False},Authorization=H); print('asks for a film',r[0],str(r[1])[:200]); q=r[1].get('requestId') if isinstance(r[1],dict) else None; print('approve',O('POST','/v1/Request/movie/approve',{'id':q,'is4K':False}))
r=call(b,'POST','/api/v2/Requests/tv',{'theMovieDbId':87108,'requestAll':True,'latestSeason':False,'firstSeason':False,'seasons':[],'languageCode':'en'},Authorization=H); print('asks for a series',r[0],str(r[1])[:200]); q=r[1].get('requestId') if isinstance(r[1],dict) else None; print('approve',O('POST','/v1/Request/tv/approve',{'id':q}))
film('movies/The Matrix Reloaded (2003)','The Matrix Reloaded (2003).mkv',nfo('movie','The Matrix Reloaded',604))
for e in range(1,6): film('tv/Chernobyl/Season 01',f'Chernobyl S01E0{e}.mkv')
(DATA/'tv/Chernobyl/tvshow.nfo').write_text(nfo('tvshow','Chernobyl',87108,360893)[1]); sh('chmod','-R','a+rwX',str(DATA)); call(m['base'],'POST','/Library/Refresh',Authorization=m['auth'])
print('the media server after',until(240,lambda:sum('Reloaded' in x[0] or x[0]=='Chernobyl' for x in items())>=2),items()); print('now waiting for Ombi\'s own schedule, from',time.strftime('%H:%M:%S'),there(movie(604)),there(show(87108)))
print('the film after',until(4200,lambda:of(movie(604),'available'),20)); print('the series after',until(300,lambda:of(show(87108),'fullyAvailable'),10)); time.sleep(30)
held('on its own schedule Ombi finds the film',of(movie(604),'available'),str(there(movie(604)))); held('and the series',of(show(87108),'fullyAvailable'),str(there(show(87108))))
said=[x for _,x in TOLD[n:]]; print('TOLD',[x[:300] for x in said])
for title in('Matrix Reloaded','Chernobyl'): held(f'and who asked is told: {title}',any('vailable' in x and title in x and 'ana' in x for x in said))
print(sh('docker','logs','--tail','40','msvc-ombi')[-3000:]); print('BROKEN:',BAD); a.terminate(); sys.exit(1 if BAD else 0)
