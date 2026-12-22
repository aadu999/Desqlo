#import <Cocoa/Cocoa.h>
#import <ApplicationServices/ApplicationServices.h>
#include "forms.h"
#include "classic.h"
@interface Controller:NSObject<NSWindowDelegate>
@end
static Controller *controller;
static NSWindow *window;
static NSTextField *state,*url;
static NSTextView *output;
static NSScrollView *notice;
static NSTextField *noticeTitle;
static NSProgressIndicator *spinner;
static NSView *signalDot;
static BOOL isAgent,compact;
static NSTextField *gatewayTitle,*gatewayNote,*gatewayAddress;
static NSButton *startServer,*stopServer,*openDashboard,*showLog,*editPort,*shareHere;
static BOOL editingPort,running;
static NSString *savedPort;
static int used[9];
static NSView *pages[9];
static NSButton *nav[9];
static const char *names[9],*hints[9];
static NSTextField *headline,*summary;
static NSControl *entries[9][5];
static int selected,top,left;
static NSColor *rgb(int color){
    return [NSColor colorWithSRGBRed:(color>>16)/255. green:((color>>8)&255)/255. blue:(color&255)/255. alpha:1];
}
@interface Art:NSView
@property int role;
@end
@implementation Art
- (BOOL)isFlipped{return YES;}
- (void)drawRect:(NSRect)rect{illustrate(NSGraphicsContext.currentContext.CGContext,self.role);}
@end
static void art(int role,NSRect frame){
    Art *view=[[Art alloc]initWithFrame:frame];view.role=role;
    [window.contentView addSubview:view];
}
// Keep native button semantics, keyboard activation and accessibility.
@interface ClassicButton:NSButton
@property BOOL sidebar;
@property BOOL accent;
@end
@implementation ClassicButton
- (void)drawRect:(NSRect)rect{
    BOOL active=self.sidebar && self.state==NSControlStateValueOn;
    int background=self.highlighted?0x29535c:active?ACTIVE:self.sidebar?INK:self.accent?MINT:FIELD;
    [rgb(background) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:10 yRadius:10]fill];
    int foreground=self.highlighted?TEXT:active?MINT:self.sidebar?SUB:self.accent?INK:TEXT;
    NSDictionary *attrs=@{NSFontAttributeName:[NSFont systemFontOfSize:self.sidebar?14:13 weight:NSFontWeightSemibold],
                           NSForegroundColorAttributeName:rgb(foreground)};
    NSSize size=[self.title sizeWithAttributes:attrs];
    [self.title drawAtPoint:NSMakePoint(self.sidebar?44:floor((NSWidth(self.bounds)-size.width)/2),
         floor((NSHeight(self.bounds)-size.height)/2)) withAttributes:attrs];
}
@end
// A native pop-up menu with the same surface and text contrast as the fields.
@interface ClassicPopup:NSPopUpButton
@end
@implementation ClassicPopup
- (void)drawRect:(NSRect)rect{
    [rgb(self.highlighted?0x29535c:FIELD) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:self.bounds xRadius:10 yRadius:10]fill];
    [self.titleOfSelectedItem drawAtPoint:NSMakePoint(13,10) withAttributes:@{
        NSFontAttributeName:[NSFont systemFontOfSize:14],NSForegroundColorAttributeName:rgb(TEXT)}];
    [@"▾" drawAtPoint:NSMakePoint(NSWidth(self.bounds)-26,8) withAttributes:@{
        NSFontAttributeName:[NSFont systemFontOfSize:16],NSForegroundColorAttributeName:rgb(MINT)}];
}
@end
static NSTextField *label(NSString *title,int size,BOOL bold){
    NSTextField *l=[NSTextField wrappingLabelWithString:title];
    l.font=[NSFont systemFontOfSize:size weight:bold?NSFontWeightSemibold:NSFontWeightRegular];
    l.preferredMaxLayoutWidth=636;
    return l;
}
static NSTextField *caption(NSString *title,int size,BOOL bold,int color,NSRect frame){
    NSTextField *l=label(title,size,bold);
    l.frame=frame;l.preferredMaxLayoutWidth=frame.size.width;l.textColor=rgb(color);
    [window.contentView addSubview:l];return l;
}
static ClassicButton *make(NSString *s,SEL action,int tag){
    ClassicButton *b=[[ClassicButton alloc]initWithFrame:NSZeroRect];
    b.title=s;b.target=controller;b.action=action;b.tag=tag;b.bordered=NO;
    b.font=[NSFont systemFontOfSize:13 weight:NSFontWeightSemibold];
    return b;
}
// The action tags and fields still come from the shared form. Only the
// gateway gets a task-oriented layout instead of the generic field grid.
static void gatewayState(void){
    startServer.hidden=running;
    stopServer.hidden=openDashboard.hidden=!running;
    editPort.hidden=running;
    editPort.title=editingPort?@"Cancel edit":@"Edit port";
    entries[0][0].superview.hidden=!editingPort;
    gatewayAddress.hidden=editingPort;
    gatewayAddress.stringValue=url.stringValue;
    [shareHere setFrameOrigin:NSMakePoint(running?343:197,NSMinY(startServer.frame))];
    [gatewayAddress setFrameSize:NSMakeSize(running?664:520,28)];
    [window recalculateKeyViewLoop];
}
static void card(NSView *parent,NSRect rect){
    NSView *surface=[[NSView alloc]initWithFrame:rect];
    surface.wantsLayer=YES;
    surface.layer.backgroundColor=rgb(0x141f30).CGColor;
    surface.layer.cornerRadius=16;
    surface.layer.borderWidth=1;
    surface.layer.borderColor=rgb(0x27374b).CGColor;
    [parent addSubview:surface positioned:NSWindowBelow relativeTo:nil];
}
static void gatewayLayout(int height){
    NSView *view=pages[0];
    int y=compact?145:158, total=compact?306:344, pad=compact?14:20;
    view.frame=NSMakeRect(245,height-y-total,705,total);
    int first=compact?130:144, second=total-first-pad;
    card(view,NSMakeRect(0,total-first,705,first));
    card(view,NSMakeRect(0,0,705,second));
    gatewayAddress=label(@"",16,YES);
    gatewayAddress.textColor=rgb(MINT);gatewayAddress.selectable=YES;
    gatewayAddress.lineBreakMode=NSLineBreakByTruncatingMiddle;
    gatewayAddress.frame=NSMakeRect(20,total-pad-32,658,28);
    [view addSubview:gatewayAddress];
    NSView *port=entries[0][0].superview;
    port.frame=NSMakeRect(20,total-pad-38,150,38);
    entries[0][0].frame=NSMakeRect(11,8,128,20);
    savedPort=entries[0][0].stringValue;
    int actions=total-first+pad;
    startServer.frame=openDashboard.frame=NSMakeRect(20,actions,165,40);
    stopServer.frame=NSMakeRect(195,actions,136,40);
    editPort=make(@"Edit port",@selector(togglePort:),0);
    editPort.frame=NSMakeRect(565,total-pad-38,120,38);[view addSubview:editPort];
    gatewayTitle.frame=NSMakeRect(20,second-pad-24,654,24);
    gatewayNote.frame=NSMakeRect(20,second-pad-73,664,42);
    gatewayNote.preferredMaxLayoutWidth=664;
    entries[0][1].superview.frame=NSMakeRect(20,pad,451,38);
    entries[0][1].frame=NSMakeRect(11,8,429,20);
    for(NSButton *b in view.subviews)if([b isKindOfClass:NSButton.class]){
        if(b.tag==10)b.frame=NSMakeRect(483,pad,202,38);
        if(b.tag==61){shareHere=b;b.frame=NSMakeRect(343,actions,208,40);}
    }
    [window.contentView addSubview:showLog];
    showLog.frame=NSMakeRect(830,NSMinY(view.frame)-48,120,34);
    gatewayState();
}
static void positionNotice(void){
    if(!notice)return;
    BOOL gateway=!isAgent && selected==0;
    CGFloat y=gateway?NSMinY(pages[0].frame)-41:
        NSHeight(window.contentView.bounds)-(compact?225:238)-used[selected];
    CGFloat available=y-(compact?17:32);
    if(gateway)available-=6;
    CGFloat lines=ceil([output.string boundingRectWithSize:NSMakeSize(646,CGFLOAT_MAX)
        options:NSStringDrawingUsesLineFragmentOrigin attributes:@{NSFontAttributeName:output.font}].size.height);
    CGFloat h=MIN(available,MAX(46,lines+26));
    notice.frame=NSMakeRect(245,y-h-(gateway?15:9),705,h);
    noticeTitle.frame=NSMakeRect(247,y,550,19);
    spinner.frame=NSMakeRect(gateway?800:930,y,16,16);
}
static void selectPage(int index){
    selected=index;
    for(int i=0;i<=page;i++){
        pages[i].hidden=i!=index;
        nav[i].state=i==index?NSControlStateValueOn:NSControlStateValueOff;
        nav[i].needsDisplay=YES;
    }
    headline.stringValue=@(heading(names[index]));summary.stringValue=@(hints[index]);
    BOOL gateway=!isAgent && selected==0;
    url.hidden=gateway;showLog.hidden=!gateway;
    positionNotice();
    [window recalculateKeyViewLoop];
}
static void tab(const char *title,const char *hint){
    page++;names[page]=title;hints[page]=hint;
    int height=NSHeight(window.contentView.bounds);
    ClassicButton *item=make(@(title),@selector(navigate:),page);
    item.sidebar=YES;item.frame=NSMakeRect(12,height-(compact?154:167)-page*(compact?47:49),181,44);
    if(item.sidebar){
        NSArray *symbols=isAgent?@[@"display",@"link",@"lock.shield",@"hammer",@"terminal",@"square.grid.2x2"]:
            @[@"network",@"desktopcomputer",@"lock.shield",@"cloud",@"person.circle",@"sparkles",@"antenna.radiowaves.left.and.right",@"globe",@"arrow.left.arrow.right"];
        NSImage *symbol=[NSImage imageWithSystemSymbolName:symbols[item.tag] accessibilityDescription:nil];
        NSImage *icon=[symbol imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:15 weight:NSFontWeightMedium]];
        NSImageView *view=[NSImageView imageViewWithImage:icon];
        view.frame=NSMakeRect(15,13,18,18);
        view.contentTintColor=rgb(0x80cbd1);
        [view setAccessibilityElement:NO];
        [item addSubview:view];
    }
    nav[page]=item;[window.contentView addSubview:item];
    NSView *view=[[NSView alloc]initWithFrame:NSMakeRect(245,height-531,705,329)];
    pages[page]=view;[window.contentView addSubview:view];
    top=329;
}
static void row(void){left=0;top-=compact?42:47;used[page]=329-top;}
static void addButton(ClassicButton *b){
    CGFloat width=ceil([b.title sizeWithAttributes:@{NSFontAttributeName:b.font}].width)+34;
    b.frame=NSMakeRect(left,top,MAX(width,92),38);
    left=NSMaxX(b.frame)+10;[pages[page] addSubview:b];
}
static void section(const char *heading,const char *note){
    top-=42;
    NSTextField *l=label(@(heading),19,YES);l.textColor=rgb(TEXT);
    l.frame=NSMakeRect(0,top,700,26);[pages[page] addSubview:l];
    if(!isAgent && page==0)gatewayTitle=l;
    top-=49;used[page]=329-top;
    l=label(@(note),14,NO);l.textColor=rgb(SUB);
    if(!isAgent && page==0)gatewayNote=l;
    l.frame=NSMakeRect(0,top,610,44);[pages[page] addSubview:l];
}
static void bindfield(int i,const char *title,NSControl *field,int browse){
    row();NSTextField *l=label(@(title),13,YES);
    l.textColor=rgb(TEXT);l.frame=NSMakeRect(0,top+8,167,21);
    [pages[page] addSubview:l];entries[page][i]=field;
    [field setAccessibilityLabel:@(title)];
    int width=browse?427:529;
    if([field isKindOfClass:NSTextField.class]){
        if(!isAgent && page==0){
            l.hidden=YES;
            ((NSTextField *)field).placeholderAttributedString=[[NSAttributedString alloc]
                initWithString:@(title) attributes:@{NSForegroundColorAttributeName:rgb(SUB)}];
        }
        NSView *surface=[[NSView alloc]initWithFrame:NSMakeRect(176,top,width,38)];
        surface.wantsLayer=YES;surface.layer.backgroundColor=rgb(FIELD).CGColor;surface.layer.cornerRadius=9;surface.layer.borderWidth=1;surface.layer.borderColor=rgb(0x2b3a50).CGColor;
        NSTextField *e=(NSTextField*)field;e.bordered=NO;e.drawsBackground=NO;
        e.textColor=rgb(TEXT);e.font=[NSFont systemFontOfSize:14];
        e.frame=NSMakeRect(11,8,width-22,20);[surface addSubview:e];[pages[page] addSubview:surface];
    }else{
        field.frame=NSMakeRect(176,top,width,38);[pages[page] addSubview:field];
    }
    left=176+width+10;
    if(browse)addButton(make(@"Browse",@selector(browse:),browse*10+i));
}
static void field(int i,const char *title,const char *initial,int kind){
    NSTextField *e=kind==1?[NSSecureTextField new]:[NSTextField new];
    e.stringValue=@(initial);e.cell.scrollable=YES;e.cell.wraps=NO;
    bindfield(i,title,e,kind>1?kind:0);
}
static void choice(int i,const char *title,const char *values){
    NSPopUpButton *popup=[[ClassicPopup alloc]initWithFrame:NSZeroRect pullsDown:NO];[popup addItemsWithTitles:[@(values) componentsSeparatedByString:@"|"]];
    bindfield(i,title,popup,0);
}
static void button(int n,const char *title){
    ClassicButton *b=make(@(title),@selector(click:),n);b.accent=primary(n)||(isAgent&&n==25);addButton(b);
    if(!isAgent && page==0)switch(n){
        case 1:startServer=b;break;
        case 2:stopServer=b;break;
        case 8:openDashboard=b;b.accent=YES;break;
        case 19:showLog=b;break;
    }
}
static int current(void){return selected;}
@implementation Controller
- (void)togglePort:(NSButton *)sender{
    if(busy || running)return;
    editingPort=!editingPort;
    if(!editingPort)entries[0][0].stringValue=savedPort;
    gatewayState();
    [window makeFirstResponder:editingPort?entries[0][0]:sender];
}
- (void)navigate:(NSButton *)sender{[window makeFirstResponder:nil];selectPage((int)sender.tag);}
- (void)tick:(NSTimer *)unused {refresh(context);}
- (void)windowWillClose:(NSNotification *)unused {[NSApp stop:nil];}
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender{
    [NSApp stop:nil];return NSTerminateCancel;
}
- (void)browse:(NSButton *)sender{
    NSOpenPanel *picker=[NSOpenPanel openPanel];
    picker.canChooseDirectories=sender.tag/10==2;picker.canChooseFiles=!picker.canChooseDirectories;
    if([picker runModal]==NSModalResponseOK)entries[current()][sender.tag%10].stringValue=picker.URL.path;
}
- (void)click:(NSButton *)sender{
    if(busy)return;
    int n=(int)sender.tag,tab=current();
    if(!isAgent && n>=60 && n<=60+page){ [window makeFirstResponder:nil];selectPage(n-60);return; }
    if(n==49||n==50){
        NSAlert *alert=[NSAlert new];
        BOOL screen=CGPreflightScreenCaptureAccess(),input=AXIsProcessTrusted();
        alert.messageText=@"Mac permissions";
        alert.informativeText=n==49?(screen&&input?@"Screen Recording and Accessibility are enabled.":screen?@"Enable Accessibility for Desqlo Server for keyboard and pointer control.":@"Enable Screen & System Audio Recording for Desqlo Server, then reopen it."):
            screen&&input?@"Screen Recording and Accessibility are enabled.":
            screen?@"Enable Accessibility for Desqlo Agent, then reopen it.":@"Enable Screen & System Audio Recording for Desqlo Agent, then reopen it.";
        [alert addButtonWithTitle:@"Done"];
        if(!screen||!input)[alert addButtonWithTitle:@"Open Settings"];
        if([alert runModal]==NSAlertSecondButtonReturn){
            NSString *path=[@"x-apple.systempreferences:com.apple.preference.security?Privacy_" stringByAppendingString:screen?@"Accessibility":@"ScreenCapture"];
            [[NSWorkspace sharedWorkspace] openURL:[NSURL URLWithString:path]];
        }
        return;
    }
    const char *msg=confirmation(n);
    if(msg){
        NSAlert *alert=[NSAlert new];alert.messageText=sender.title;alert.informativeText=@(msg);
        [alert addButtonWithTitle:@"Cancel"];[alert addButtonWithTitle:@"Continue"];
        if([alert runModal]!=NSAlertSecondButtonReturn)return;
    }
    const char *args[5];NSString *strings[5];
    for(int i=0;i<5;i++){
        NSControl *e=entries[tab][i];
        strings[i]=[e isKindOfClass:NSPopUpButton.class]?[(NSPopUpButton*)e titleOfSelectedItem]:e.stringValue;
        args[i]=strings[i]?strings[i].UTF8String:"";
    }
    beginAction();
    submit(n,tab,args);
    if(n==56||n==57)entries[tab][0].stringValue=@"";
    for(int i=0;i<5;i++)if([entries[tab][i] isKindOfClass:NSSecureTextField.class])entries[tab][i].stringValue=@"";
}
@end
void update_panel(const char *s,const char *u,const char *d){
    state.stringValue=@(s);url.stringValue=@(u);
    if(!isAgent){
        running=strstr(s,"Running")!=NULL;
        if(running)editingPort=NO;
        const char *port=strstr(s,"Port ");
        if(port && atoi(port+5)>0){
            savedPort=[NSString stringWithFormat:@"%d",atoi(port+5)];
            if(!editingPort)entries[0][0].stringValue=savedPort;
        }
        gatewayState();
    }
    BOOL warning=routeIssue(s),pending=routePending(s);
    state.textColor=rgb(warning?0xffb38e:pending?0x83caff:TEXT);
    signalDot.layer.backgroundColor=rgb(warning?0xffb38e:pending?0x83caff:strstr(s,"Stopped")?SUB:MINT).CGColor;
    BOOL changed=![output.string isEqualToString:@(d)];
    if(changed){output.string=@(d);[output scrollRangeToVisible:NSMakeRange(0,0)];}
    busy=inProgress(d);
    BOOL issue=!busy && activityIssue(d);
    [output setAccessibilityLabel:@"Latest activity"];
    int color=issue?0xffb38e:busy?0x83caff:MINT;
    noticeTitle.stringValue=busy?@"In progress":issue?@"Needs attention":@"Latest update";
    noticeTitle.textColor=rgb(color);
    positionNotice();
    if(changed && window.visible && output.string.length && !busy){
        NSAccessibilityPostNotificationWithUserInfo(window,NSAccessibilityAnnouncementRequestedNotification,
          @{NSAccessibilityAnnouncementKey:noticeTitle.stringValue, NSAccessibilityPriorityKey:@(NSAccessibilityPriorityMedium)});
    }
    notice.layer.borderColor=[rgb(color) colorWithAlphaComponent:0.26].CGColor;
    if(busy)[spinner startAnimation:nil];else [spinner stopAnimation:nil];
}
void show_qr(const char *v,const char *description,const unsigned char *pixels,int size,int verify){
    NSAlert *alert=[NSAlert new];alert.messageText=verify?@"Verify browser":(!strncmp(v,"https://",8)?@"Dashboard":@"Pair device");
    alert.informativeText=@(description);
    [alert addButtonWithTitle:verify?@"Cancel":@"Done"];
    if(verify)[alert addButtonWithTitle:@"Verify and pair"];
    int scale=280/size,w=size*scale;
    NSBitmapImageRep *rep=[[NSBitmapImageRep alloc]initWithBitmapDataPlanes:NULL pixelsWide:w pixelsHigh:w bitsPerSample:8 samplesPerPixel:1 hasAlpha:NO isPlanar:NO colorSpaceName:NSDeviceWhiteColorSpace bytesPerRow:w bitsPerPixel:8];
    for(int y=0;y<w;y++)for(int x=0;x<w;x++)rep.bitmapData[y*w+x]=pixels[(y/scale)*size+x/scale];
    NSImage *img=[[NSImage alloc]initWithSize:NSMakeSize(w,w)];[img addRepresentation:rep];
    NSView *view=[[NSView alloc]initWithFrame:NSMakeRect(0,0,380,w+128)];
    NSImageView *image=[[NSImageView alloc]initWithFrame:NSMakeRect((380-w)/2,128,w,w)];image.image=img;[view addSubview:image];
    NSTextField *value=label(@(v),12,NO);value.selectable=YES;value.lineBreakMode=NSLineBreakByCharWrapping;
    value.frame=NSMakeRect(0,34,380,86);[view addSubview:value];
    NSSecureTextField *code=[[NSSecureTextField alloc]initWithFrame:NSMakeRect(0,0,380,26)];
    if(verify){code.placeholderString=@"Six-digit authenticator code";[view addSubview:code];}
    alert.accessoryView=view;alert.window.sharingType=NSWindowSharingNone;
    if(verify)alert.window.initialFirstResponder=code;
    NSTimer *timer=[NSTimer timerWithTimeInterval:verify?180:300 repeats:NO block:^(NSTimer *unused){[NSApp abortModal];}];
    [[NSRunLoop mainRunLoop] addTimer:timer forMode:NSModalPanelRunLoopMode];
    NSModalResponse result=[alert runModal];[timer invalidate];
    const char *args[5]={code.stringValue.UTF8String,"","","",""};
    beginAction();
    perform(context,verify && result==NSAlertSecondButtonReturn?26:28,args);
}
void show_panel(void *data,int agent,const char *h,const char *uuid,const char *port,const char *initial){
    @autoreleasepool{
        context=data;[NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        controller=[Controller new];NSApp.delegate=(id)controller;
        isAgent=agent;
        int height=MIN(744, NSHeight(NSScreen.mainScreen.visibleFrame)-34);
        height=MAX(600,height);compact=height<690;
        window=[[NSWindow alloc]initWithContentRect:NSMakeRect(0,0,990,height) styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable backing:NSBackingStoreBuffered defer:NO];
        window.title=agent?@"Desqlo Agent":@"Desqlo Server";window.delegate=controller;window.releasedWhenClosed=NO;
        NSMenu *bar=[NSMenu new];NSMenuItem *item=[bar addItemWithTitle:@"" action:nil keyEquivalent:@""];
        item.submenu=[NSMenu new];
        NSMenuItem *quit=[item.submenu addItemWithTitle:[@"Quit " stringByAppendingString:window.title] action:@selector(performClose:) keyEquivalent:@"q"];quit.target=window;
        item=[bar addItemWithTitle:@"Edit" action:nil keyEquivalent:@""];item.submenu=[[NSMenu alloc]initWithTitle:@"Edit"];
        [item.submenu addItemWithTitle:@"Cut" action:@selector(cut:) keyEquivalent:@"x"];
        [item.submenu addItemWithTitle:@"Copy" action:@selector(copy:) keyEquivalent:@"c"];
        [item.submenu addItemWithTitle:@"Paste" action:@selector(paste:) keyEquivalent:@"v"];
        [item.submenu addItemWithTitle:@"Select All" action:@selector(selectAll:) keyEquivalent:@"a"];NSApp.mainMenu=bar;
        window.appearance=[NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
        window.backgroundColor=rgb(BACK);
        window.contentView.wantsLayer=YES;window.contentView.layer.backgroundColor=rgb(BACK).CGColor;
        NSView *rail=[[NSView alloc]initWithFrame:NSMakeRect(0,0,205,height)];
        rail.wantsLayer=YES;rail.layer.backgroundColor=rgb(INK).CGColor;
        [window.contentView addSubview:rail];
        art(BRAND,NSMakeRect(25,height-58,28,32));
        caption(@"Desqlo",23,YES,TEXT,NSMakeRect(62,height-60,139,32));
        caption(agent?@"AGENT":@"SERVER",11,YES,SUB,NSMakeRect(27,height-103,166,16));
        caption(@"●   Local controls",13,NO,MINT,NSMakeRect(25,22,164,20));
        art(agent?MONITOR:SERVER,NSMakeRect(794,height-134,156,108));
        signalDot=[[NSView alloc]initWithFrame:NSMakeRect(246,height-36,9,9)];
        signalDot.wantsLayer=YES;signalDot.layer.cornerRadius=4.5;
        [window.contentView addSubview:signalDot];
        headline=caption(@"",29,YES,TEXT,NSMakeRect(245,height-82,530,38));
        summary=caption(@"",14,NO,SUB,NSMakeRect(245,height-147,524,61));
        state=caption(@"Checking…",12,YES,TEXT,NSMakeRect(264,height-42,525,21));
        url=caption(@"",14,NO,MINT,NSMakeRect(245,height-179,705,21));
        url.selectable=YES;url.lineBreakMode=NSLineBreakByTruncatingMiddle;
        layout(agent,h,uuid,port);
        if(!agent)gatewayLayout(height);
        noticeTitle=caption(@"Activity",13,YES,MINT,NSZeroRect);
        spinner=[NSProgressIndicator new];spinner.style=NSProgressIndicatorStyleSpinning;
        spinner.controlSize=NSControlSizeSmall;spinner.displayedWhenStopped=NO;[window.contentView addSubview:spinner];
        NSScrollView *scroll=[[NSScrollView alloc]initWithFrame:NSMakeRect(245,22,705,height-568)];
        notice=scroll;scroll.wantsLayer=YES;scroll.layer.cornerRadius=12;scroll.layer.masksToBounds=YES;scroll.layer.borderWidth=1;
        scroll.hasVerticalScroller=YES;scroll.backgroundColor=rgb(INK);
        output=[[NSTextView alloc]initWithFrame:NSMakeRect(0,0,680,height-568)];
        output.editable=NO;output.selectable=YES;output.backgroundColor=rgb(INK);output.textColor=rgb(TEXT);
        output.font=[NSFont systemFontOfSize:14];output.textContainerInset=NSMakeSize(10,compact?5:10);
        output.verticallyResizable=YES;output.textContainer.widthTracksTextView=YES;output.autoresizingMask=NSViewWidthSizable;scroll.documentView=output;
        [window.contentView addSubview:scroll];selectPage(startPage(names,initial));
        [window center];[window makeKeyAndOrderFront:nil];[NSApp activateIgnoringOtherApps:YES];
        [NSTimer scheduledTimerWithTimeInterval:.25 target:controller selector:@selector(tick:) userInfo:nil repeats:YES];
        [NSApp run];
    }
}
