int resp_01(void) { return 1; }
extern int resp_02(void); extern int resp_03(void); extern int resp_04(void);
extern int resp_05(void); extern int resp_06(void); extern int resp_07(void); extern int resp_08(void);
int resp_total(void) { return resp_01()+resp_02()+resp_03()+resp_04()+resp_05()+resp_06()+resp_07()+resp_08(); }
