// Keep route health separate from the result of the last local action.
static int routeIssue(const char *status){
    return strstr(status,"Relay retry") || strstr(status,"Check TLS storage") || strstr(status,"DNS retry") || strstr(status,"TLS retry") || strstr(status,"DuckDNS failed");
}
static int routePending(const char *status){
    return strstr(status,"Connecting relay") || strstr(status,"Requesting TLS")!=NULL;
}
static int activityIssue(const char *detail){
    return strstr(detail,"Relay authentication timed out") || strstr(detail,"Cannot save the certificate") || !strncmp(detail,"Unavailable",11) || strstr(detail,"exited") || strstr(detail,"failed");
}
// The bridge sends Working… before every result. A queued snapshot from
// before the click must not unlock the form while the request is in flight.
static int awaitingStart;
static void beginAction(void){busy=1;awaitingStart=1;}
static int inProgress(const char *detail){
    if(!strcmp(detail,"Working…")){awaitingStart=0;return 1;}
    return awaitingStart;
}
// Shared artwork in logical points, with the origin in the top left.
static const char *heading(const char *section){
    if(!strcmp(section,"Gateway")) return "Server dashboard";
    if(!strcmp(section,"Session")) return "Share this computer";
    if(!strcmp(section,"This computer")) return "Share this computer";
    if(!strcmp(section,"Cloudflare")) return "Cloudflare Tunnel";
    if(!strcmp(section,"Account")) return "Admin account";
    if(!strcmp(section,"Enroll")) return "Pair this computer";
    if(!strcmp(section,"Tools")) return "Engineering tools";
    if(!strcmp(section,"Browser MFA")) return "Browser access";
    return section;
}
static int primary(int action){
    switch(action){
        case 1:case 3:case 9:case 12:case 20:case 22:
        case 30:case 33:case 40:case 45:case 48:case 51:case 55:case 56:return 1;
        default:return 0;
    }
}
#define MINT 0x60edcd
#define INK 0x0a111f
#define BACK 0x101827
#define FIELD 0x1e2b3e
#define TEXT 0xeff5ff
#define SUB 0xa2b2c8
#define ACTIVE 0x173436
#ifdef __APPLE__
typedef CGContextRef Canvas;
#else
typedef cairo_t *Canvas;
#endif
static void polygon(Canvas c,int fill,int outline,const double *p,int count){
#ifdef __APPLE__
    CGContextBeginPath(c);
    CGContextMoveToPoint(c,p[0],p[1]);
    for(int i=2;i<count;i+=2)CGContextAddLineToPoint(c,p[i],p[i+1]);
    CGContextClosePath(c);
    CGContextSetRGBFillColor(c,(fill>>16)/255.,((fill>>8)&255)/255.,(fill&255)/255.,1);
    CGContextSetRGBStrokeColor(c,(outline>>16)/255.,((outline>>8)&255)/255.,(outline&255)/255.,1);
    CGContextSetLineWidth(c,2);
    CGContextDrawPath(c,outline?kCGPathFillStroke:kCGPathFill);
#else
    cairo_move_to(c,p[0],p[1]);
    for(int i=2;i<count;i+=2)cairo_line_to(c,p[i],p[i+1]);
    cairo_close_path(c);
    cairo_set_source_rgb(c,(fill>>16)/255.,((fill>>8)&255)/255.,(fill&255)/255.);
    if(outline){
        cairo_fill_preserve(c);
        cairo_set_source_rgb(c,(outline>>16)/255.,((outline>>8)&255)/255.,(outline&255)/255.);
        cairo_set_line_width(c,2);
        cairo_stroke(c);
    }else cairo_fill(c);
#endif
}
#define SHAPE(fill,line,...) do { const double points[]={__VA_ARGS__}; \
    polygon(c,fill,line,points,sizeof(points)/sizeof(double)); } while(0)
static void mark(Canvas c,int x,int y){
    for(int i=0;i<2;i++,x+=13)
        SHAPE(i?MINT:0x42a6b6,0,x,y+7,x+11,y,x+11,y+23,x,y+30);
}
enum Illustration {BRAND,MONITOR,SERVER};
static void illustrate(Canvas c,int role){
    if(role==BRAND){mark(c,1,1);return;}
    for(int x=0;x<150;x+=9)
        for(int y=0;y<98;y+=9)SHAPE(0x223344,0,x,y,x+2,y,x+2,y+2,x,y+2);
    if(role==MONITOR){
        SHAPE(0x31758a,0,64,79,90,79,99,92,55,92);
        SHAPE(0x173847,0x42a6b6,22,13,132,13,132,80,22,80);
        SHAPE(0x0e1e2a,0,28,19,126,19,126,73,28,73);
        mark(c,65,30);
    }else{
        const int faces[]={0x1a4e56,0x193649,0x152b40},lines[]={MINT,0x4ebccc,0x41769d};
        for(int n=2;n>=0;n--){
            int y=10+n*18;
            SHAPE(n?0x1e445b:0x277c86,0,20,y+25,78,y+51,136,y+25,136,y+31,78,y+57,20,y+31);
            SHAPE(faces[n],lines[n],20,y+25,78,y,136,y+25,78,y+51);
            for(int x=30;x<48;x+=6){
                int a=y+30+(x-30)/2;
                SHAPE(MINT,0,x,a,x+3,a+1,x+3,a+3,x,a+2);
            }
        }
    }
}
#undef SHAPE
